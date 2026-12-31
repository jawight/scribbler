use super::*;
use egui::{
    Event, Pos2, RawInput, Rect, Shape,
    text::{CCursor, CCursorRange},
};
use scribbler::{
    project::{Item, Kind},
    rich_text::{CharacterFormat, FormatChange, StyleKind},
};

struct Manuscript {
    workspace: Workspace,
    context: egui::Context,
    body: Uuid,
    quote: Uuid,
    cue: Uuid,
    primary_clip: Rect,
    writable: bool,
}

impl Manuscript {
    fn new(text: &str) -> Self {
        let mut workspace = Workspace::blank();
        let mut item = Item::new("Style witness", Kind::Text);
        item.text = text.into();
        let body = item.id;
        workspace.project.items[0].children = vec![item];
        workspace.open_in_pane(Some(body), false);
        let quote = workspace.project.formatting.save_style(
            "Quote",
            StyleKind::Paragraph,
            CharacterFormat::default(),
        );
        let cue = workspace.project.formatting.save_style(
            "Cue",
            StyleKind::Character,
            CharacterFormat {
                bold: true,
                ..Default::default()
            },
        );
        let context = egui::Context::default();
        context.global_style_mut(|style| {
            style.animation_time = 0.0;
            style.scroll_animation = egui::style::ScrollAnimation::none();
        });
        Self {
            workspace,
            context,
            body,
            quote,
            cue,
            primary_clip: Rect::NOTHING,
            writable: true,
        }
    }

    fn apply(&mut self, document: Uuid, style: Uuid, phrase: &str) {
        let formatting = self.workspace.project.formatting.clone();
        let item = self.workspace.project.get_mut(document).unwrap();
        let range = substring(item, phrase);
        assert!(formatting.apply_style(
            style,
            item.rich_text.get_or_insert_with(Default::default),
            &item.text,
            range,
        ));
    }

    fn focus(&self, document: Uuid, secondary: bool, first: usize, last: usize) {
        let body = scrivenings::body_id(document, secondary);
        let item = self.workspace.project.get(document).unwrap();
        let mut state = egui::TextEdit::load_state(&self.context, body).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(item.text[..first].chars().count()),
            CCursor::new(item.text[..last].chars().count()),
        )));
        state.store(&self.context, body);
        self.context.memory_mut(|memory| memory.request_focus(body));
    }

    fn caret_in(&self, phrase: &str) {
        let byte = substring(self.workspace.project.get(self.body).unwrap(), phrase).start + 1;
        self.focus(self.body, false, byte, byte);
    }

    fn selection(&self, document: Uuid, secondary: bool) -> Range<usize> {
        let item = self.workspace.project.get(document).unwrap();
        rich_view::cursor_bytes(
            &self.context,
            scrivenings::body_id(document, secondary),
            &item.text,
        )
        .unwrap()
    }

    fn selected(&self, document: Uuid, secondary: bool) -> &str {
        &self.workspace.project.get(document).unwrap().text[self.selection(document, secondary)]
    }

    fn draw(&mut self, events: Vec<Event>, command: bool) -> egui::FullOutput {
        self.draw_command(events, command.then_some(Command::SameStyle))
    }

    fn draw_command(&mut self, events: Vec<Event>, command: Option<Command>) -> egui::FullOutput {
        let workspace = &mut self.workspace;
        let primary_clip = &mut self.primary_clip;
        let modifiers = events
            .iter()
            .find_map(|event| match event {
                Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        self.context.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1100.0, 720.0))),
                events,
                modifiers,
                ..Default::default()
            },
            |ui| {
                workspace.find.begin_window(ui.ctx());
                workspace.begin_formatting_finder(ui.ctx(), false);
                egui::Panel::top("same style toolbar").show_inside(ui, |ui| workspace.toolbar(ui));
                if let Some(command) = command {
                    workspace.find.formatting.queue(ui.ctx(), command);
                }
                egui::CentralPanel::default().show_inside(ui, |ui| {
                    if !self.writable {
                        ui.disable();
                    }
                    if workspace.secondary.is_some() {
                        ui.columns(2, |panes| {
                            *primary_clip = panes[0].clip_rect().intersect(panes[0].max_rect());
                            workspace.editor(&mut panes[0], false);
                            workspace.editor(&mut panes[1], true);
                        });
                    } else {
                        workspace.editor(ui, false);
                    }
                });
                workspace.finish_formatting_finder(ui, false);
                workspace.find.end_window(ui.ctx());
            },
        )
    }

    fn next(&mut self) {
        self.draw(vec![], true);
        self.draw(vec![], false);
    }

    fn click(&mut self, label: &str) -> egui::FullOutput {
        fn locate(shape: &Shape, label: &str) -> Option<Pos2> {
            match shape {
                Shape::Text(text) if text.galley.job.text == label => {
                    Some(text.visual_bounding_rect().center())
                }
                Shape::Vec(shapes) => shapes.iter().find_map(|shape| locate(shape, label)),
                _ => None,
            }
        }
        self.context.enable_accesskit();
        let output = self.draw(vec![], false);
        let pos = crate::toolbar_icons::control_position(&output, label)
            .or_else(|| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| locate(&shape.shape, label))
            })
            .unwrap_or_else(|| panic!("missing {label}"));
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.draw(vec![Event::PointerMoved(pos), button(true)], false);
        self.draw(vec![button(false)], false)
    }
}

fn substring(item: &Item, phrase: &str) -> Range<usize> {
    let start = item.text.find(phrase).unwrap();
    start..start + phrase.len()
}

#[test]
fn enss_t01_advances_complete_paragraph_occurrences_and_wraps() {
    let mut fixture = Manuscript::new("First\nplain\nSecond A\nSecond B\nplain\nThird");
    for phrase in ["First", "Second A", "Second B", "Third"] {
        fixture.apply(fixture.body, fixture.quote, phrase);
    }
    let original = fixture.workspace.project.get(fixture.body).unwrap().clone();
    fixture.draw(vec![], false);
    fixture.caret_in("First");
    fixture.draw(vec![], false);
    fixture.click("Edit");
    fixture.click("Find");
    fixture.click("Select Next in Same Style");
    assert_eq!(
        fixture.selected(fixture.body, false),
        "Second A\nSecond B\n"
    );
    fixture.next();
    assert_eq!(fixture.selected(fixture.body, false), "Third");
    fixture.next();
    assert_eq!(fixture.selected(fixture.body, false), "First\n");
    assert_eq!(
        fixture.workspace.project.get(fixture.body).unwrap(),
        &original
    );
}

#[test]
fn enss_t02_character_style_has_priority_inside_a_named_paragraph() {
    let mut fixture = Manuscript::new("First cue stays\nplain\nSecond quote\nOther Cue here");
    let body = fixture.body;
    fixture.apply(body, fixture.quote, "First cue stays");
    fixture.apply(body, fixture.quote, "Second quote");
    let other = fixture.workspace.project.formatting.save_style(
        "Other",
        StyleKind::Paragraph,
        CharacterFormat::default(),
    );
    fixture.apply(body, other, "Other Cue here");
    fixture.apply(body, fixture.cue, "cue");
    fixture.apply(body, fixture.cue, "Cue");
    // A direct formatting change inside the second Cue does not split its assignment.
    let item = fixture.workspace.project.get_mut(body).unwrap();
    let start = substring(item, "Cue").start;
    item.rich_text.as_mut().unwrap().apply(
        &item.text,
        start..start + 1,
        FormatChange::Italic(true),
    );
    fixture.draw(vec![], false);
    fixture.caret_in("cue");
    fixture.next();
    assert_eq!(fixture.selected(body, false), "Cue");
    fixture.caret_in("First");
    fixture.next();
    assert_eq!(fixture.selected(body, false), "Second quote\n");
}

#[test]
fn enss_t03_backward_selection_uses_the_lower_edge_and_ignores_lookalikes() {
    let mut fixture = Manuscript::new("first cue, visual twin, second cue, remainder\nthird cue");
    let body = fixture.body;
    fixture.apply(body, fixture.cue, "first cue");
    fixture.apply(body, fixture.cue, "second cue");
    fixture.apply(body, fixture.cue, "third cue");
    let item = fixture.workspace.project.get_mut(body).unwrap();
    let lookalike = substring(item, "visual twin");
    item.rich_text
        .as_mut()
        .unwrap()
        .apply(&item.text, lookalike, FormatChange::Bold(true));
    let high = substring(item, "remainder").start + 4;
    fixture.draw(vec![], false);
    fixture.focus(body, false, high, 2);
    fixture.next();
    assert_eq!(fixture.selected(body, false), "second cue");
}

#[test]
fn enss_t04_unstyled_occurrences_include_directly_formatted_text() {
    let mut fixture = Manuscript::new(
        "Styled first\nPlain first\nStyled next\nPlain second with Cue\nStyled last",
    );
    let body = fixture.body;
    for phrase in ["Styled first", "Styled next", "Styled last"] {
        fixture.apply(body, fixture.quote, phrase);
    }
    let item = fixture.workspace.project.get_mut(body).unwrap();
    let italic = substring(item, "Plain second");
    item.rich_text
        .as_mut()
        .unwrap()
        .apply(&item.text, italic, FormatChange::Italic(true));
    fixture.apply(body, fixture.cue, "Cue");
    fixture.draw(vec![], false);
    fixture.caret_in("Plain first");
    fixture.next();
    assert_eq!(fixture.selected(body, false), "Plain second with Cue\n");
    fixture.next();
    assert_eq!(fixture.selected(body, false), "Plain first\n");
}

#[test]
fn enss_t05_scrivenings_reveals_offscreen_hit_and_excludes_the_other_split() {
    let mut fixture = Manuscript::new(&format!("First quote\n{}", "filler\n".repeat(100)));
    let first = fixture.body;
    fixture.apply(first, fixture.quote, "First quote");
    let mut later = Item::new("Second", Kind::Text);
    later.text = "Second quote".into();
    let mut other = Item::new("Other split", Kind::Text);
    other.text = "Another quote".into();
    let mut outside = Item::new("Outside", Kind::Text);
    outside.text = "Outside quote".into();
    let (later_id, other_id, outside_id) = (later.id, other.id, outside.id);
    let mut group = Item::new("Manuscript", Kind::Folder);
    let group_id = group.id;
    group
        .children
        .push(fixture.workspace.project.items[0].children.remove(0));
    group.children.push(later);
    fixture.workspace.project.items[0].children = vec![group, other, outside];
    for (id, phrase) in [
        (later_id, "Second quote"),
        (other_id, "Another quote"),
        (outside_id, "Outside quote"),
    ] {
        fixture.apply(id, fixture.quote, phrase);
    }
    fixture.workspace.open_in_pane(Some(group_id), false);
    fixture.workspace.open_in_pane(Some(other_id), true);
    fixture.workspace.continuous[0] = true;
    fixture.workspace.preferences.scrivenings.include_group_text = false;
    fixture.draw(vec![], false);
    fixture.focus(other_id, true, 1, 3);
    fixture.caret_in("First quote");
    fixture.workspace.active_secondary = false;
    fixture.draw(vec![], false);
    let later = scrivenings::body_id(later_id, false);
    let before = fixture.context.read_response(later).unwrap().rect;
    assert!(!before.intersects(fixture.primary_clip));
    fixture.next();
    fn paints_quote(shape: &Shape, clip: Rect) -> bool {
        match shape {
            Shape::Text(text) => {
                text.galley.job.text == "Second quote"
                    && clip.intersects(text.visual_bounding_rect())
            }
            Shape::Vec(shapes) => shapes.iter().any(|shape| paints_quote(shape, clip)),
            _ => false,
        }
    }

    let visibly_revealed = (0..6).any(|_| {
        let output = fixture.draw(vec![], false);
        let body = fixture.context.read_response(later).unwrap().rect;
        body.intersects(fixture.primary_clip)
            && output.shapes.iter().any(|shape| {
                paints_quote(
                    &shape.shape,
                    shape.clip_rect.intersect(fixture.primary_clip),
                )
            })
    });
    assert_eq!(fixture.selected(later_id, false), "Second quote");
    assert_eq!(
        fixture.workspace.scrivenings_sessions[0].current,
        Some(later_id)
    );
    assert!(fixture.context.memory(|memory| memory.has_focus(later)));
    let revealed = fixture.context.read_response(later).unwrap().rect;
    assert!(
        visibly_revealed,
        "{before:?} moved to {revealed:?}, pane clip {:?}",
        fixture.primary_clip
    );
    assert_eq!(fixture.selection(other_id, true), 1..3);
    assert!(!fixture.workspace.active_secondary);
    fixture.next();
    assert_eq!(fixture.selected(first, false), "First quote\n");
    assert_eq!(fixture.selection(other_id, true), 1..3);
    assert!(
        fixture
            .context
            .read_response(scrivenings::body_id(outside_id, false))
            .is_none()
    );
}

#[test]
fn enss_t06_only_occurrence_is_selected_and_undo_is_preserved() {
    let mut fixture = Manuscript::new("Solo style");
    let body = fixture.body;
    fixture.apply(body, fixture.quote, "Solo style");
    fixture.draw(vec![], false);
    fixture.focus(body, false, 2, 2);
    fixture.draw(vec![Event::Text("X".into())], false);
    let edited = fixture.workspace.project.get(body).unwrap().clone();
    assert_eq!(edited.text, "SoXlo style");
    fixture.next();
    assert_eq!(fixture.selected(body, false), "SoXlo style");
    fixture.next();
    assert_eq!(fixture.selected(body, false), "SoXlo style");
    assert_eq!(fixture.workspace.project.get(body).unwrap(), &edited);
    fixture.draw(
        vec![Event::Key {
            key: Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::COMMAND,
        }],
        false,
    );
    assert_eq!(
        fixture.workspace.project.get(body).unwrap().text,
        "Solo style"
    );

    let mut empty = Manuscript::new("");
    empty.draw(vec![], false);
    empty.focus(empty.body, false, 0, 0);
    empty.next();
    assert_eq!(empty.selection(empty.body, false), 0..0);
    assert!(
        empty
            .workspace
            .project
            .get(empty.body)
            .unwrap()
            .text
            .is_empty()
    );
}

#[test]
fn enss_t07_whole_paragraph_selection_prefers_paragraph_style_then_character_style() {
    for (named_paragraph, whole, expected) in [
        (true, true, "Next Quote\n"),
        (true, false, "Next Cue"),
        (false, true, "Next Cue"),
    ] {
        let mut fixture = Manuscript::new("Cue begins here\nplain\nNext Quote\nNext Cue");
        let body = fixture.body;
        if named_paragraph {
            fixture.apply(body, fixture.quote, "Cue begins here");
        }
        fixture.apply(body, fixture.quote, "Next Quote");
        fixture.apply(body, fixture.cue, "Cue begins");
        fixture.apply(body, fixture.cue, "Next Cue");
        fixture.draw(vec![], false);
        let end = if whole { "Cue begins here\n".len() } else { 5 };
        fixture.focus(body, false, 0, end);
        fixture.next();
        assert_eq!(fixture.selected(body, false), expected);
    }

    let mut fixture = Manuscript::new("Cue begins here\nplain\nNext combined\nNext Cue");
    let body = fixture.body;
    let formatting = &mut fixture.workspace.project.formatting;
    let combined = formatting.save_style(
        "Combined",
        StyleKind::ParagraphAndCharacter,
        CharacterFormat::default(),
    );
    formatting.styles.last_mut().unwrap().paragraph = Some(Default::default());
    fixture.apply(body, combined, "Cue begins here");
    fixture.apply(body, combined, "Next combined");
    fixture.apply(body, fixture.cue, "Cue begins");
    fixture.apply(body, fixture.cue, "Next Cue");
    let item = fixture.workspace.project.get(body).unwrap();
    let format = item.rich_text.as_ref().unwrap().format_at(0);
    assert_eq!(format.named_style, Some(fixture.cue));
    assert_eq!(format.paragraph_named_style, Some(combined));
    fixture.draw(vec![], false);
    fixture.focus(body, false, 0, "Cue begins here\n".len());
    fixture.next();
    assert_eq!(fixture.selected(body, false), "Next combined\n");
    fixture.focus(body, false, 0, 5);
    fixture.next();
    assert_eq!(fixture.selected(body, false), "Next Cue");
}

#[test]
fn enss_t08_end_of_document_uses_the_style_of_the_final_character() {
    let mut fixture = Manuscript::new("First Cue, ordinary text, Last Cue");
    let body = fixture.body;
    fixture.apply(body, fixture.cue, "First Cue");
    fixture.apply(body, fixture.cue, "Last Cue");
    fixture.draw(vec![], false);
    let end = fixture.workspace.project.get(body).unwrap().text.len();
    fixture.focus(body, false, end, end);
    fixture.next();
    assert_eq!(fixture.selected(body, false), "First Cue");
}

#[test]
fn enss_t09_paragraph_ranges_merge_only_through_matching_terminators() {
    for matching_terminator in [true, false] {
        let mut fixture = Manuscript::new("First quote\nplain\nSecond contains Cue\nThird quote");
        let body = fixture.body;
        for phrase in ["First quote", "Second contains Cue", "Third quote"] {
            fixture.apply(body, fixture.quote, phrase);
        }
        fixture.apply(body, fixture.cue, "Cue");
        let item = fixture.workspace.project.get_mut(body).unwrap();
        let direct = substring(item, "contains");
        let terminator = substring(item, "Second contains Cue").end;
        let rich = item.rich_text.as_mut().unwrap();
        rich.apply(&item.text, direct, FormatChange::Italic(true));
        if !matching_terminator {
            rich.apply(
                &item.text,
                terminator..terminator + 1,
                FormatChange::Set(CharacterFormat::default()),
            );
        }
        fixture.draw(vec![], false);
        fixture.caret_in("First quote");
        fixture.next();
        assert_eq!(
            fixture.selected(body, false),
            if matching_terminator {
                "Second contains Cue\nThird quote"
            } else {
                "Second contains Cue"
            }
        );
    }
}

#[test]
fn enss_t10_imported_paragraph_style_stops_at_the_actual_assignment_boundary() {
    let mut fixture =
        Manuscript::new("Earlier quote\nplain\nQuoted Cue prefix ordinary suffix\nLater unstyled");
    let body = fixture.body;
    fixture.apply(body, fixture.quote, "Earlier quote");
    let item = fixture.workspace.project.get_mut(body).unwrap();
    let prefix = substring(item, "Quoted Cue prefix");
    let rich = item.rich_text.as_mut().unwrap();
    assert!(rich.apply(
        &item.text,
        prefix,
        FormatChange::NamedParagraph(fixture.quote),
    ));
    fixture.apply(body, fixture.cue, "Cue");
    let original = fixture.workspace.project.get(body).unwrap().clone();
    fixture.draw(vec![], false);

    fixture.caret_in("Earlier quote");
    fixture.next();
    assert_eq!(fixture.selected(body, false), "Quoted Cue prefix");

    fixture.caret_in("ordinary suffix");
    fixture.next();
    assert_eq!(fixture.selected(body, false), "plain\n");
    fixture.next();
    assert_eq!(
        fixture.selected(body, false),
        " ordinary suffix\nLater unstyled"
    );
    assert_eq!(fixture.workspace.project.get(body).unwrap(), &original);
}

#[path = "all_style_tests.rs"]
mod all_style_tests;

#[path = "copy_markdown_tests.rs"]
mod copy_markdown_tests;

#[path = "copy_disjoint_tests.rs"]
mod copy_disjoint_tests;

#[path = "delete_disjoint_tests.rs"]
mod delete_disjoint_tests;

#[path = "cut_disjoint_tests.rs"]
mod cut_disjoint_tests;

#[path = "type_disjoint_tests.rs"]
mod type_disjoint_tests;
