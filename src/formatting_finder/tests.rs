#![allow(
    clippy::single_range_in_vec_init,
    reason = "The tests intentionally assert selections containing one range"
)]

use super::*;
use scribbler::{
    organization::ReferenceTarget,
    project::{Item, Kind, Project},
    rich_text::{
        AnnotationKind, FormatChange, FormattingLibrary, ImageSource, ParagraphFormat,
        ParagraphKeep, RevisionSettings, RichText, StyleKind,
    },
    writing::FindDirection::{Backward, Forward},
};

fn item(title: &str, text: &str) -> Item {
    let mut item = Item::new(title, Kind::Text);
    item.text = text.to_owned();
    item.rich_text = Some(RichText::default());
    item
}

fn highlight(title: &str, text: &str, ranges: impl IntoIterator<Item = Range<usize>>) -> Item {
    let mut item = item(title, text);
    for range in ranges {
        item.rich_text.as_mut().unwrap().apply(
            text,
            range,
            FormatChange::Highlight(Some(TextColor::rgb(255, 255, 0))),
        );
    }
    item
}

fn ranges(item: &Item, settings: &Settings, phrase: &str) -> Vec<Range<usize>> {
    search::ranges(item, settings, phrase, None, RevisionSettings::default())
        .into_iter()
        .map(|hit| hit.range)
        .collect()
}

fn frame(ctx: &egui::Context, event: Option<egui::Event>, mut draw: impl FnMut(&mut egui::Ui)) {
    let _ = ctx.run_ui(
        egui::RawInput {
            events: event.into_iter().collect(),
            ..Default::default()
        },
        |ui| draw(ui),
    );
}

fn key_event(key: Key, modifiers: Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn fixture_workspace() -> Workspace {
    let (mut workspace, _) = Workspace::new(None, true);
    workspace.project = Project::new("Formatting Finder fixture");
    workspace.startup = false;
    workspace.preferences_path = None;
    workspace
}

#[test]
fn fbf_t01_direction_scope_scrivenings_and_reference() {
    let mut workspace = fixture_workspace();
    let first = highlight("First", "hit caret hit", [0..3, 10..13]);
    let nested = highlight("Nested", "hit", [0..3]);
    let research = highlight("Research", "hit", [0..3]);
    let ids = [first.id, nested.id, research.id];
    let mut branch = Item::new("Branch", Kind::Folder);
    branch.children.push(nested);
    let mut pdf = highlight("PDF", "hit", [0..3]);
    pdf.external_media = Some("artifact.pdf".into());
    workspace.project.items[0].children = vec![first, branch, item("Empty", "")];
    workspace.project.items[1].children = vec![pdf, research];
    workspace.project.items[2].children = vec![highlight("Trash", "hit", [0..3])];
    let settings = Settings {
        scope: Scope::Current,
        ..Default::default()
    };
    let candidates = search::binder_text(&workspace.project);
    assert_eq!([candidates[0], candidates[1], candidates[3]], ids);
    assert_eq!(candidates.len(), 4);

    let run = |candidates: &[Uuid], origin, selection, direction| {
        navigate(
            candidates,
            Some(origin),
            &selection,
            direction,
            None,
            |id| {
                search::ranges(
                    workspace.project.get(id).unwrap(),
                    &settings,
                    "",
                    None,
                    RevisionSettings::default(),
                )
            },
        )
        .map(|(id, hit)| (id, hit.range))
    };
    assert_eq!(
        run(&ids[..1], ids[0], 7..7, Forward),
        Some((ids[0], 10..13))
    );
    assert_eq!(run(&ids[..1], ids[0], 7..7, Backward), Some((ids[0], 0..3)));
    assert_eq!(
        run(&ids[..2], ids[0], 10..13, Forward),
        Some((ids[1], 0..3))
    );
    assert_eq!(run(&ids[..2], ids[1], 0..3, Forward), Some((ids[0], 0..3)));
    assert_eq!(
        run(&candidates, ids[1], 0..3, Forward),
        Some((ids[2], 0..3))
    );
    assert_eq!(
        run(&candidates, ids[0], 0..3, Backward),
        Some((ids[2], 0..3))
    );
    assert_eq!(run(&ids[2..], ids[2], 0..3, Forward), Some((ids[2], 0..3)));

    let ctx = egui::Context::default();
    let widget = Id::new("docked reference selection");
    let target = Editor::reference(ids[0], widget, true);
    workspace.find.formatting.settings = Some(settings);
    frame(&ctx, None, |ui| {
        workspace.begin_formatting_finder(ui.ctx(), false);
        find_view::select_editor(ui.ctx(), widget, "hit caret hit", 7..7);
        workspace.observe_formatting_editor(ui, target);
        workspace
            .find
            .formatting
            .queue(ui.ctx(), Command::Navigate(Forward));
        workspace.finish_formatting_finder(ui, false);
    });
    assert_eq!(
        rich_view::cursor_bytes(&ctx, widget, "hit caret hit"),
        Some(10..13)
    );

    frame(&ctx, Some(key_event(Key::Enter, Modifiers::NONE)), |ui| {
        workspace.find.formatting.controls(ui, &Settings::default());
        workspace.finish_formatting_finder(ui, false);
    });
    assert_eq!(
        rich_view::cursor_bytes(&ctx, widget, "hit caret hit"),
        Some(0..3)
    );
}

#[test]
fn fbf_t02_character_traits_literal_boundaries_and_unicode() {
    let phrase = "Café A.* twice A.*";
    let mut item = item("Traits", &format!("Bold {phrase} struck\nKeep together\n"));
    let start = 5;
    let end = start + phrase.len();
    let rich = item.rich_text.as_mut().unwrap();
    rich.apply(&item.text, 0..end, FormatChange::Bold(true));
    rich.apply(&item.text, start..end, FormatChange::Underline(true));
    rich.apply(&item.text, start..start + 5, FormatChange::Italic(true));
    rich.apply(
        &item.text,
        end + 1..end + 7,
        FormatChange::Strikethrough(true),
    );
    rich.apply_paragraph_style(
        end + 8,
        ParagraphFormat {
            keep_with_next: ParagraphKeep::Atomic,
            ..Default::default()
        },
    );
    let mut settings = Settings {
        criterion: Criterion::Character,
        ..Default::default()
    };
    assert!(ranges(&item, &settings, "").is_empty());
    settings.traits.bold = true;
    settings.traits.underline = true;
    assert_eq!(ranges(&item, &settings, "a.*"), [start..end]);
    assert_eq!(ranges(&item, &settings, "CAFÉ A.*"), [start..end]);
    assert!(ranges(&item, &settings, "cafe\u{301}").is_empty());
    assert!(ranges(&item, &settings, "Bold Café").is_empty());
    settings.traits = search::Traits {
        strikethrough: true,
        ..Default::default()
    };
    assert_eq!(ranges(&item, &settings, "struck"), [end + 1..end + 7]);
    settings.traits = search::Traits {
        keep: true,
        ..Default::default()
    };
    assert_eq!(ranges(&item, &settings, "Keep"), [end + 8..item.text.len()]);
}

#[test]
fn fbf_t03_colors_linked_inline_notes_and_revision_round_trip() {
    let mut item = item("Notes", "one two red blue inline comment footnote");
    let red = TextColor::rgb(202, 34, 25);
    let blue = TextColor::rgb(13, 45, 212);
    let palette = RevisionSettings::default();
    let revision = palette.color(RevisionLevel::First);
    let rich = item.rich_text.as_mut().unwrap();
    rich.apply(&item.text, 0..3, FormatChange::Highlight(Some(red)));
    rich.apply(&item.text, 4..7, FormatChange::Highlight(Some(blue)));
    rich.apply(&item.text, 8..16, FormatChange::Foreground(Some(revision)));
    rich.apply(&item.text, 12..16, FormatChange::Strikethrough(true));
    let blue_note = rich
        .add_annotation(&item.text, 8..11, AnnotationKind::InlineAnnotation, "")
        .unwrap();
    rich.annotation_mut(blue_note).unwrap().color = Some(blue);
    let red_note = rich
        .add_annotation(&item.text, 12..16, AnnotationKind::InlineAnnotation, "")
        .unwrap();
    rich.annotation_mut(red_note).unwrap().color = Some(red);
    rich.add_annotation(&item.text, 17..23, AnnotationKind::InlineFootnote, "")
        .unwrap();
    rich.add_annotation(
        &item.text,
        24..31,
        AnnotationKind::Comment,
        "unique note phrase",
    )
    .unwrap();
    rich.add_annotation(&item.text, 32..40, AnnotationKind::Footnote, "other body")
        .unwrap();

    let mut settings = Settings::default();
    assert_eq!(ranges(&item, &settings, ""), [0..3, 4..7]);
    settings.highlight = search::ColorFilter {
        limited: true,
        color: TextColor::rgb(201, 35, 25),
    };
    assert_eq!(ranges(&item, &settings, ""), [0..3]);
    settings.criterion = Criterion::Foreground;
    settings.foreground = search::ColorFilter {
        limited: true,
        color: blue,
    };
    assert!(ranges(&item, &settings, "").is_empty());

    settings.criterion = Criterion::InlineAnnotation;
    settings.annotation_color = blue;
    for (rule, expected) in [
        (search::ColorRule::Any, vec![8..11, 12..16]),
        (search::ColorRule::Include, vec![8..11]),
        (search::ColorRule::Exclude, vec![12..16]),
    ] {
        settings.annotation_rule = rule;
        assert_eq!(ranges(&item, &settings, ""), expected);
    }
    settings.criterion = Criterion::InlineFootnote;
    assert_eq!(ranges(&item, &settings, "INLINE"), [17..23]);
    settings.criterion = Criterion::LinkedNote;
    assert_eq!(ranges(&item, &settings, "unique"), [24..31]);
    settings.note = search::Note::Comment;
    assert_eq!(ranges(&item, &settings, ""), [24..31]);
    settings.note = search::Note::Footnote;
    assert_eq!(ranges(&item, &settings, "other"), [32..40]);
    assert!(ranges(&item, &settings, "unique").is_empty());

    settings.criterion = Criterion::Revision;
    assert_eq!(ranges(&item, &settings, ""), [8..16]);
    let mut changed = palette;
    changed.colors[0] = blue;
    assert!(search::ranges(&item, &settings, "", None, changed).is_empty());
    let data = scribbler::compile::encode_sync_rtf(&item.text, item.rich_text.as_ref(), None, false)
        .unwrap();
    let (text, rich) = scribbler::interchange::decode_rtf_text(&data).unwrap();
    item.text = text;
    item.rich_text = rich;
    assert_eq!(ranges(&item, &settings, "blue"), [8..16]);
    settings.criterion = Criterion::Highlight;
    settings.highlight.color = red;
    assert_eq!(ranges(&item, &settings, ""), [0..3]);

    let imported = br"{\rtf1\ansi{\colortbl;\red202\green34\blue25;} {\cb1 Imported} plain}";
    let (text, rich) = scribbler::interchange::decode_rtf_text(imported).unwrap();
    item.text = text;
    item.rich_text = rich;
    let start = item.text.find("Imported").unwrap();
    assert_eq!(
        ranges(&item, &settings, ""),
        [start..start + "Imported".len()]
    );
}

#[test]
fn fbf_t04_link_destination_exact_replacement_and_named_undo() {
    let mut workspace = fixture_workspace();
    let mut manuscript = item("Manuscript", "Old out");
    let target = item("Current Title", "");
    let document = manuscript.id;
    let target_id = target.id;
    let broken = Uuid::new_v4();
    let rich = manuscript.rich_text.as_mut().unwrap();
    rich.set_link(&manuscript.text, 0..3, ReferenceTarget::Item(target_id));
    rich.set_link(
        &manuscript.text,
        4..7,
        ReferenceTarget::External("https://example.com/destination".into()),
    );
    let settings = Settings {
        criterion: Criterion::Link,
        ..Default::default()
    };
    assert_eq!(ranges(&manuscript, &settings, "DESTINATION"), [4..7]);
    workspace.project.items[0].children = vec![manuscript, target];
    let ctx = egui::Context::default();
    let editor = Editor::new(document, Id::new("link update"), false, false, true);
    frame(&ctx, None, |ui| {
        assert!(!workspace.replace_formatting_link(ui, editor, 0..0));
        assert!(!workspace.replace_formatting_link(ui, editor, 0..2));
        find_view::select_editor(ui.ctx(), editor.widget, "Old out", 0..3);
        assert!(workspace.replace_formatting_link(ui, editor, 0..3));
        let item = workspace.project.get_mut(document).unwrap();
        assert_eq!(item.text, "Current Title out");
        assert_eq!(search::document_link(item, &(0..13)), Some(target_id));
        assert_eq!(
            rich_view::cursor_bytes(ui.ctx(), editor.widget, &item.text),
            Some(0..13)
        );
        assert_eq!(
            workspace.shared_text_history.action(item, false),
            Some("Update Document Link")
        );
        assert!(
            workspace
                .shared_text_history
                .replay(ui, editor.widget, item, false)
        );
        assert_eq!(item.text, "Old out");
        assert_eq!(search::document_link(item, &(0..3)), Some(target_id));
        assert_eq!(
            rich_view::cursor_bytes(ui.ctx(), editor.widget, &item.text),
            Some(0..3)
        );
        item.rich_text
            .as_mut()
            .unwrap()
            .set_link(&item.text, 0..3, ReferenceTarget::Item(broken));
        assert!(!workspace.replace_formatting_link(ui, editor, 0..3));
        assert_eq!(workspace.project.get(document).unwrap().text, "Old out");
    });
}

#[test]
fn fbf_t05_styles_preserved_tables_and_images() {
    let mut item = item("Table and images", "Heading\nWord plain placeholder");
    let mut library = FormattingLibrary::default();
    let paragraph = library.save_style("Heading", StyleKind::Paragraph, Default::default());
    let character = library.save_style("Word", StyleKind::Character, Default::default());
    let rich = item.rich_text.as_mut().unwrap();
    library.apply_style(paragraph, rich, &item.text, 0..0);
    library.apply_style(character, rich, &item.text, 8..12);
    rich.set_preserved_formatting(&item.text, 13..18, true);
    let table_a = rich.insert_table_at(&item.text, 8, 2, 2).unwrap();
    let table_b = rich.insert_table_at(&item.text, 8, 2, 2).unwrap();
    let table_c = rich.insert_table_at(&item.text, 8, 2, 2).unwrap();
    rich.table_mut(table_b)
        .unwrap()
        .set_cell(1, 1, "later phrase");
    let anchor = item.text.len();
    rich.insert_image(
        &mut item.text,
        anchor,
        "embedded.png".into(),
        ImageSource::Embedded("".into()),
    )
    .unwrap();
    let linked_at = item.text.len();
    rich.insert_image(
        &mut item.text,
        linked_at,
        "Alias".into(),
        ImageSource::Linked("/unavailable disk/linked.png".into()),
    )
    .unwrap();

    let image_ranges: Vec<_> = rich
        .images()
        .iter()
        .map(|image| image.anchor..image.anchor + scribbler::rich_text::IMAGE_MARKER.len_utf8())
        .collect();
    let mut settings = Settings {
        criterion: Criterion::Style,
        ..Default::default()
    };
    for (style, range) in [(paragraph, 0..8), (character, 8..12)] {
        let style = library
            .styles
            .iter()
            .find(|candidate| candidate.id == style);
        let found = search::ranges(&item, &settings, "", style, RevisionSettings::default());
        assert_eq!(found, [Hit { range, table: None }]);
    }
    settings.criterion = Criterion::Preserved;
    assert_eq!(ranges(&item, &settings, "plain"), [13..18]);
    settings.criterion = Criterion::Image;
    assert_eq!(
        ranges(&item, &settings, "embedded.png"),
        [image_ranges[0].clone()]
    );
    assert_eq!(
        ranges(&item, &settings, "linked.png"),
        [image_ranges[1].clone()]
    );
    assert!(ranges(&item, &settings, "placeholder").is_empty());
    settings.criterion = Criterion::Table;
    let tables = search::ranges(&item, &settings, "", None, RevisionSettings::default());
    assert_eq!(
        search::ranges(&item, &settings, "LATER", None, RevisionSettings::default()),
        [Hit {
            range: 8..8,
            table: Some(table_b)
        }]
    );
    for (previous, direction, expected) in [
        (table_a, Forward, Some(table_b)),
        (table_b, Forward, Some(table_c)),
        (table_c, Forward, None),
        (table_c, Backward, Some(table_b)),
        (table_b, Backward, Some(table_a)),
    ] {
        assert_eq!(
            search::nearest(&tables, &(8..8), direction, Some(previous)).and_then(|hit| hit.table),
            expected
        );
    }
}

#[test]
fn fbf_t05_screenplay_reveals_whole_tables_and_advances_same_anchor() {
    use crate::{rich_view::BodyView, script_view::ScriptView};
    use scribbler::scriptwriting::{ScriptDocument, ScriptFormat};

    let mut workspace = fixture_workspace();
    let mut item = item("Screenplay", &"An action line.\n".repeat(80));
    let anchor = item.text.len();
    let rich = item.rich_text.as_mut().unwrap();
    let first = rich.insert_table_at(&item.text, anchor, 2, 2).unwrap();
    let second = rich.insert_table_at(&item.text, anchor, 2, 2).unwrap();
    for (table, cell) in [(first, "First clue"), (second, "Second clue")] {
        rich.table_mut(table).unwrap().set_cell(1, 1, cell);
    }
    item.script = Some(ScriptDocument::from_body(&item.text));
    let document = item.id;
    let widget = Id::new(("body", document, false));
    let editor = Editor::new(document, widget, false, false, true);
    let (text, rich, script) = (
        item.text.clone(),
        item.rich_text.clone(),
        item.script.clone(),
    );
    workspace.project.items[0].children = vec![item];
    workspace.find.formatting.settings = Some(Settings {
        criterion: Criterion::Table,
        scope: Scope::Current,
        ..Default::default()
    });
    workspace.find.formatting.phrase = "clue".into();

    let ctx = egui::Context::default();
    let mut first_header = None;
    frame(&ctx, None, |ui| {
        crate::typewriter::show(ui, ("script editor", widget), |ui, _| {
            let id = ui.make_persistent_id(Id::new(first));
            first_header = Some(id);
            let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
                ui.ctx(),
                id,
                true,
            );
            state.set_open(false);
            state.store(ui.ctx());
        });
    });
    let mut view = ScriptView::default();
    let format = ScriptFormat::default();
    let mut time = 0.0;
    let mut draw = |workspace: &mut Workspace, direction, events| {
        time += 1.0;
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(640.0, 400.0),
                )),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                workspace.begin_formatting_finder(ui.ctx(), false);
                let item = workspace.project.get_mut(document).unwrap();
                assert!(!view.draw(
                    ui,
                    item,
                    &format,
                    false,
                    BodyView::Pane {
                        secondary: false,
                        scroll: Default::default(),
                        line_numbers: Default::default(),
                    },
                    |_, _| {},
                ));
                workspace.observe_formatting_editor(ui, editor);
                if let Some(direction) = direction {
                    workspace
                        .find
                        .formatting
                        .queue(ui.ctx(), Command::Navigate(direction));
                }
                workspace.finish_formatting_finder(ui, false);
            },
        )
    };
    let visible_text = |output: &egui::FullOutput, label| {
        output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text)
                    if text.galley.text() == label && clipped.clip_rect.contains(text.pos) =>
                {
                    Some(text.pos + text.galley.size() / 2.0)
                }
                _ => None,
            })
    };
    let click = |pos, pressed| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]
    };
    assert!(visible_text(&draw(&mut workspace, None, vec![]), "First clue").is_none());
    let first_header = first_header.unwrap();
    let first_open = || {
        egui::collapsing_header::CollapsingState::load(&ctx, first_header)
            .unwrap()
            .is_open()
    };
    assert!(!first_open());
    find_view::select_editor(&ctx, widget, &text, 0..0);
    for (direction, table, cell) in [
        (Forward, first, "First clue"),
        (Forward, second, "Second clue"),
        (Backward, first, "First clue"),
    ] {
        draw(&mut workspace, Some(direction), vec![]);
        assert!(rich_view::has_found_table(&ctx, widget, table));
        assert_eq!(
            rich_view::cursor_bytes(&ctx, widget, &text),
            Some(anchor..anchor)
        );
        let mut visible = false;
        for _ in 0..20 {
            visible |= visible_text(&draw(&mut workspace, None, vec![]), cell).is_some();
        }
        assert!(
            visible,
            "matching table cell should scroll into view: {cell}"
        );
        assert!(rich_view::has_found_table(&ctx, widget, table));
    }
    let output = draw(&mut workspace, None, vec![]);
    let cell = visible_text(&output, "First clue").unwrap();
    draw(&mut workspace, None, vec![egui::Event::PointerMoved(cell)]);
    draw(&mut workspace, None, click(cell, true));
    draw(&mut workspace, None, click(cell, false));
    assert!(ctx.memory(|memory| memory.focused().is_none_or(|id| id == widget)));
    let item = workspace.project.get(document).unwrap();
    assert_eq!(item.text, text);
    assert_eq!(item.rich_text, rich);
    assert_eq!(item.script, script);
}

#[test]
fn fbf_t06_exhaustion_empty_scope_relaunch_and_closed_panel() {
    let mut workspace = fixture_workspace();
    let first = highlight("First", "highlight", [0..9]);
    let id = first.id;
    let editor = Editor::new(id, Id::new("main body"), false, false, true);
    workspace.project.items[0].children = vec![first];
    let ctx = egui::Context::default();
    let settings = Settings {
        scope: Scope::Current,
        highlight: search::ColorFilter {
            limited: true,
            color: TextColor::rgb(255, 255, 0),
        },
        foreground: search::ColorFilter {
            limited: true,
            color: TextColor::rgb(21, 42, 108),
        },
        note: search::Note::Footnote,
        link: Link::Document,
        annotation_rule: search::ColorRule::Exclude,
        revision: RevisionLevel::Fifth,
        traits: search::Traits {
            bold: true,
            ..Default::default()
        },
        ..Default::default()
    };
    workspace.find.formatting.settings = Some(settings.clone());
    workspace.find.formatting.phrase = "missing".into();
    frame(&ctx, None, |ui| {
        workspace.begin_formatting_finder(ui.ctx(), false);
        find_view::select_editor(ui.ctx(), editor.widget, "highlight", 1..1);
        workspace.observe_formatting_editor(ui, editor);
        workspace
            .find
            .formatting
            .queue(ui.ctx(), Command::Navigate(Forward));
        workspace.finish_formatting_finder(ui, false);
    });
    assert_eq!(workspace.find.formatting.message, "Not found");
    assert_eq!(workspace.project.get(id).unwrap().text, "highlight");
    assert_eq!(
        rich_view::cursor_bytes(&ctx, editor.widget, "highlight"),
        Some(1..1)
    );
    assert!(!workspace.find.formatting.visible);
    assert!(workspace.find.formatting.can_navigate());
    assert_eq!(workspace.preferences.formatting_find, settings);

    let path = std::env::temp_dir().join(format!(
        "scribbler-formatting-preferences-{}.json",
        Uuid::new_v4()
    ));
    workspace.preferences.formatting_find_position = Some([123, 321]);
    workspace.preferences.write(&path).unwrap();
    workspace.find.formatting.settings.as_mut().unwrap().scope = Scope::All;
    workspace.find.formatting.style = Some(Uuid::new_v4());
    workspace.find.formatting.phrase = "unsent".into();
    let saved = Preferences::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(saved.formatting_find, settings);
    assert_eq!(saved.formatting_find_position, Some([123, 321]));
    let restored = Finder::default();
    assert!(restored.phrase.is_empty() && restored.style.is_none());
    workspace.find.formatting.settings = Some(saved.formatting_find);
    frame(&ctx, None, |ui| {
        workspace.begin_formatting_finder(ui.ctx(), false);
        workspace
            .find
            .formatting
            .queue(ui.ctx(), Command::Navigate(Backward));
        workspace.finish_formatting_finder(ui, false);
    });
    assert!(workspace.find.formatting.message.is_empty());
    assert!(!workspace.find.formatting.can_navigate());
}
