use super::*;
use eframe::egui;

fn definition(start: usize, style: ListMarkerStyle) -> ListDefinition {
    ListDefinition {
        id: Uuid::new_v4(),
        start,
        style,
    }
}

fn numbers(start: usize) -> ListDefinition {
    definition(start, Marker::Number(start).style())
}

fn fixture(
    text: &str,
    entries: &[(usize, &str, usize, &ListDefinition)],
) -> (String, Option<RichText>) {
    let mut rich = RichText::default();
    let lines: Vec<_> = paragraphs(text, &[]).collect();
    for &(line, prefix, depth, list) in entries {
        let start = lines[line].start;
        assert!(text[start..].starts_with(prefix));
        assert!(rich.set_list_prefix(
            text,
            ListPrefix {
                range: start..start + prefix.len(),
                depth,
                kind: list.style.kind(list.start),
                list: Some(list.clone()),
            }
        ));
    }
    (text.into(), Some(rich))
}

fn at(text: &str, value: &str) -> Range<usize> {
    let index = text.find(value).unwrap();
    index..index
}

#[test]
fn rl_t01_repair_stops_at_plain_paragraph() {
    let list = numbers(1);
    let source = "\t1.\tAlpha\n\t7.\tBravo\n\t7.\tCharlie\nPlain\n\t8.\tDelta";
    let (mut text, mut rich) = fixture(
        source,
        &[
            (0, "\t1.\t", 0, &list),
            (1, "\t7.\t", 0, &list),
            (2, "\t7.\t", 0, &list),
            (4, "\t8.\t", 0, &list),
        ],
    );
    let sequential = at(&text, "Alpha").start;
    assert!(can_repair(&text, rich.as_ref(), sequential));
    let (mut isolated, mut isolated_rich) = (text.clone(), rich.clone());
    let caret = at(&text, "Bravo");
    assert_eq!(repair(&mut text, &mut rich, caret.clone()), Some(caret));
    assert_eq!(
        text,
        "\t1.\tAlpha\n\t2.\tBravo\n\t3.\tCharlie\nPlain\n\t8.\tDelta"
    );
    assert!(can_repair(&text, rich.as_ref(), at(&text, "Charlie").start));
    let caret = at(&isolated, "Delta");
    assert!(repair(&mut isolated, &mut isolated_rich, caret).is_some());
    assert_eq!(isolated, source.replace("\t8.\t", "\t1.\t"));
}

#[test]
fn rl_t02_adjacent_independent_lists_starts_and_spanning_selection() {
    let left = numbers(5);
    let right = numbers(1);
    let source = "\t5.\tAlpha\n\t7.\tBravo\n\t1.\tCharlie\n\t9.\tDelta";
    let (original, metadata) = fixture(
        source,
        &[
            (0, "\t5.\t", 0, &left),
            (1, "\t7.\t", 0, &left),
            (2, "\t1.\t", 0, &right),
            (3, "\t9.\t", 0, &right),
        ],
    );
    for (selection, prior, expected) in [
        (at(source, "Bravo"), "\t7.\t", "\t6.\t"),
        (at(source, "Charlie"), "\t9.\t", "\t2.\t"),
        (at(source, "Alpha").start..source.len(), "\t7.\t", "\t6.\t"),
    ] {
        let (mut text, mut rich) = (original.clone(), metadata.clone());
        assert!(can_repair(&text, rich.as_ref(), selection.start));
        assert_eq!(
            repair(&mut text, &mut rich, selection.clone()),
            Some(selection)
        );
        assert_eq!(text, source.replace(prior, expected));
    }
}

#[test]
fn rl_t03_nested_levels_and_bullets() {
    let outer = numbers(1);
    let inner = definition(
        3,
        ListMarkerStyle::Decimal {
            prefix: "(".into(),
            suffix: ")".into(),
        },
    );
    let source = "\t1.\tA\n    \t(8)\tB\n    \t(9)\tC\n\t7.\tD\n    \t(7)\tE";
    let (original, metadata) = fixture(
        source,
        &[
            (0, "\t1.\t", 0, &outer),
            (1, "    \t(8)\t", 1, &inner),
            (2, "    \t(9)\t", 1, &inner),
            (3, "\t7.\t", 0, &outer),
            (4, "    \t(7)\t", 1, &inner),
        ],
    );
    let (mut text, mut rich) = (original.clone(), metadata.clone());
    let caret = at(source, "D");
    assert!(repair(&mut text, &mut rich, caret).is_some());
    assert_eq!(text, source.replace("\t7.\t", "\t2.\t"));
    let (mut text, mut rich) = (original, metadata);
    let caret = at(source, "C");
    assert!(repair(&mut text, &mut rich, caret).is_some());
    assert_eq!(text, source.replace("(8)", "(3)").replace("(9)", "(4)"));

    let bullets = definition(1, ListMarkerStyle::Bullet("•".into()));
    let (mut text, mut rich) = fixture(
        "\t•\tA\n\t9.\tB\n\t-\tC\n\t7.\tD",
        &[
            (0, "\t•\t", 0, &bullets),
            (1, "\t9.\t", 0, &bullets),
            (2, "\t-\t", 0, &bullets),
            (3, "\t7.\t", 0, &outer),
        ],
    );
    let caret = at(&text, "B");
    assert!(repair(&mut text, &mut rich, caret).is_some());
    assert_eq!(text, "\t•\tA\n\t•\tB\n\t•\tC\n\t7.\tD");
}

#[test]
fn rl_t04_invalid_targets_do_not_repair() {
    let list = numbers(1);
    let (mut text, mut rich) = fixture(
        "Plain\n1. Manual\n\t7.\tFormatted",
        &[(2, "\t7.\t", 0, &list)],
    );
    let original = (text.clone(), rich.clone());
    assert!(can_repair(
        &text,
        rich.as_ref(),
        at(&text, "Formatted").start
    ));
    assert!(!can_repair(&text, None, at(&text, "Formatted").start));
    for caret in [0, at(&text, "Manual").start, text.len(), text.len() + 1] {
        assert!(!can_repair(&text, rich.as_ref(), caret));
        assert_eq!(repair(&mut text, &mut rich, caret..caret), None);
    }
    assert_eq!((text, rich), original);
}

#[test]
fn rl_t06_delimiters_and_logical_caret() {
    let list = numbers(9);
    let (mut text, mut rich) = fixture(
        "\t9.\tAlpha\n1. item A\n8.\tβeta\n\t2.\tOmega",
        &[
            (0, "\t9.\t", 0, &list),
            (1, "", 0, &list),
            (2, "", 0, &list),
            (3, "\t2.\t", 0, &list),
        ],
    );
    let caret = at(&text, "eta");
    let repaired = repair(&mut text, &mut rich, caret).unwrap();
    assert_eq!(
        text,
        "\t9.\tAlpha\n\t10.\t1. item A\n\t11.\t8.\tβeta\n\t12.\tOmega"
    );
    assert_eq!(repaired, at(&text, "eta"));
    assert!(
        rich.unwrap()
            .list_prefixes()
            .iter()
            .all(|mark| mark.is_valid(&text))
    );

    let bullets = definition(1, ListMarkerStyle::Bullet("-".into()));
    let (mut text, mut rich) = fixture("\t27.\tβeta", &[(0, "\t27.\t", 0, &bullets)]);
    let caret = at(&text, "eta");
    let repaired = repair(&mut text, &mut rich, caret).unwrap();
    assert!(repaired.start < at("\t27.\tβeta", "eta").start);
    assert_eq!(repaired, at(&text, "eta"));
    assert_eq!(text, "\t-\tβeta");
}

#[test]
fn repair_legacy_native_prefixes_and_soft_breaks() {
    let mut text = "1. Alpha\nα continuation\n7. Bravo".to_owned();
    let mut rich = RichText::default();
    for (marker, ordinal) in [("1. ", 1), ("7. ", 7)] {
        let start = text.find(marker).unwrap();
        assert!(rich.set_list_prefix(
            &text,
            ListPrefix {
                range: start..start + marker.len(),
                depth: 0,
                kind: scribbler::rich_text::ListKind::Numbered(ordinal),
                list: None,
            }
        ));
    }
    assert!(rich.mark_soft_break(&text, text.find('\n').unwrap()));
    let mut rich = Some(serde_json::from_str(&serde_json::to_string(&rich).unwrap()).unwrap());
    let caret = at(&text, "continuation");
    assert!(can_repair(&text, rich.as_ref(), caret.start));
    assert_eq!(repair(&mut text, &mut rich, caret.clone()), Some(caret));
    assert_eq!(text, "1. Alpha\nα continuation\n2. Bravo");
}

struct EditorHarness {
    ctx: egui::Context,
    item: scribbler::project::Item,
    id: egui::Id,
    history: crate::rich_view::TextHistory,
    editor: crate::rich_view::RichEditor,
    palette: scribbler::preferences::TextPalette,
    formatting: scribbler::rich_text::FormattingLibrary,
    enabled: bool,
    position: egui::Pos2,
}

impl EditorHarness {
    fn new(text: String, rich: Option<RichText>) -> Self {
        let mut item = scribbler::project::Item::new("List repair", scribbler::project::Kind::Text);
        item.text = text;
        item.rich_text = rich;
        Self {
            ctx: egui::Context::default(),
            item,
            id: egui::Id::new("list-repair example"),
            history: Default::default(),
            editor: Default::default(),
            palette: Default::default(),
            formatting: Default::default(),
            enabled: true,
            position: egui::Pos2::ZERO,
        }
    }

    fn run(&mut self, events: Vec<egui::Event>, replay: Option<bool>) -> egui::FullOutput {
        use crate::rich_view::{BodyView, TextSnapshot};
        self.ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                ui.add_enabled_ui(self.enabled, |ui| {
                    let before = TextSnapshot::capture(ui.ctx(), self.id, &self.item);
                    if let Some(redo) = replay {
                        assert!(self.history.replay(ui, self.id, &mut self.item, redo));
                    }
                    let mut baseline = self.item.text.clone();
                    let result = self.editor.draw(
                        ui,
                        &mut self.item,
                        self.id,
                        BodyView::Continuous(Default::default(), None),
                        &mut baseline,
                        (
                            &mut self.palette,
                            &mut self.formatting,
                            &Default::default(),
                            None,
                            false,
                            None,
                            None,
                        ),
                    );
                    if result.0 && replay.is_none() {
                        self.history.record(ui, self.id, &self.item, before);
                    }
                });
            },
        )
    }

    fn click(&mut self, pos: egui::Pos2, button: egui::PointerButton) -> egui::FullOutput {
        let event = |pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        self.run(vec![egui::Event::PointerMoved(pos), event(true)], None);
        self.run(vec![event(false)], None);
        self.run(Vec::new(), None)
    }

    fn select(&self, selection: Range<usize>) {
        use egui::text::{CCursor, CCursorRange};
        let mut state = egui::TextEdit::load_state(&self.ctx, self.id).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(self.item.text[..selection.start].chars().count()),
            CCursor::new(self.item.text[..selection.end].chars().count()),
        )));
        state.store(&self.ctx, self.id);
        self.ctx.memory_mut(|memory| memory.request_focus(self.id));
    }

    fn open_menu(&mut self, at_text: &str) -> Option<egui::Pos2> {
        let output = self.run(Vec::new(), None);
        self.position = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == self.item.text => {
                    let byte = if at_text.is_empty() {
                        self.item.text.len()
                    } else {
                        self.item.text.find(at_text).unwrap()
                    };
                    let cursor = egui::text::CCursor::new(self.item.text[..byte].chars().count());
                    let rect = text.galley.pos_from_cursor(cursor);
                    Some(text.pos + rect.center().to_vec2())
                }
                _ => None,
            })
            .expect("body text should be painted");
        self.click(self.position, egui::PointerButton::Secondary)
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == "Re-number List" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
    }
}

#[test]
fn rl_t04_context_menu_requires_editable_formatted_selection() {
    let list = numbers(1);
    let (text, rich) = fixture(
        "Plain\n1. Manual\n\t7.\tFormatted",
        &[(2, "\t7.\t", 0, &list)],
    );
    for (enabled, target, offered) in [
        (true, "Plain", false),
        (true, "Manual", false),
        (true, "Formatted", true),
        (true, "", false),
        (false, "Formatted", false),
    ] {
        let mut harness = EditorHarness::new(text.clone(), rich.clone());
        harness.enabled = enabled;
        let caret = if target.is_empty() {
            text.len()..text.len()
        } else {
            at(&text, target)
        };
        harness.select(caret);
        assert_eq!(
            harness.open_menu(target).is_some(),
            offered,
            "{target:?} enabled={enabled}"
        );
        assert_eq!(harness.item.text, text);
    }
}

#[test]
fn rl_t05_context_click_targets_selection_undo_redo_and_reopen() {
    let left = numbers(9);
    let right = numbers(1);
    let (text, rich) = fixture(
        "\t9.\tAlpha\n\t8.\tBravo\n\t1.\tCharlie\n\t7.\tDelta",
        &[
            (0, "\t9.\t", 0, &left),
            (1, "\t8.\t", 0, &left),
            (2, "\t1.\t", 0, &right),
            (3, "\t7.\t", 0, &right),
        ],
    );
    let mut outside = EditorHarness::new(text.clone(), rich.clone());
    let start = at(&text, "Bravo").start;
    outside.select(start..start + "Bravo".len());
    let menu = outside.open_menu("Delta").unwrap();
    outside.click(menu, egui::PointerButton::Primary);
    assert_eq!(outside.item.text, text.replace("\t7.\t", "\t2.\t"));
    assert_eq!(
        crate::rich_view::cursor_bytes(&outside.ctx, outside.id, &outside.item.text),
        Some(at(&outside.item.text, "Delta"))
    );

    let mut harness = EditorHarness::new(text.clone(), rich.clone());
    harness.select(at(&text, "Bravo").start..text.len());
    let menu = harness.open_menu("Delta").unwrap();
    harness.click(menu, egui::PointerButton::Primary);
    let repaired = text.replace("\t8.\t", "\t10.\t");
    assert_eq!(harness.item.text, repaired);
    assert_eq!(
        crate::rich_view::cursor_bytes(&harness.ctx, harness.id, &harness.item.text),
        Some(at(&repaired, "Bravo").start..repaired.len())
    );
    assert!(harness.ctx.memory(|memory| memory.has_focus(harness.id)));
    harness.run(Vec::new(), Some(false));
    assert_eq!(harness.item.text, text);
    assert_eq!(harness.item.rich_text, rich);
    harness.run(Vec::new(), Some(true));
    assert_eq!(harness.item.text, repaired);

    let mut project = scribbler::project::Project::new("List repair");
    let id = harness.item.id;
    assert!(project.insert(harness.item, project.items[0].id, None));
    let path = std::env::temp_dir().join(format!("list-repair-{}.scribbler", Uuid::new_v4()));
    project.write_new(&path).unwrap();
    let reopened = scribbler::project::Project::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let item = reopened.get(id).unwrap();
    assert_eq!(item.text, repaired);
    assert_eq!(item.rich_text, project.get(id).unwrap().rich_text);
}

#[test]
fn native_clipboard_copies_list_identity_per_paste() {
    let list = numbers(5);
    let (source, rich) = fixture(
        "5. Alpha\n9. Bravo\n",
        &[(0, "5. ", 0, &list), (1, "9. ", 0, &list)],
    );
    let rich = rich.unwrap();
    let fragment = rich.clipboard_selection(&source, 0..source.len()).unwrap();
    let mut text = String::new();
    let mut rich = RichText::default();
    for offset in [0, source.len()] {
        rich.replace_from_clipboard(
            &mut text,
            offset..offset,
            &source,
            Some(fragment.clone()),
            Default::default(),
            false,
        );
    }
    let ids: Vec<_> = rich
        .list_prefixes()
        .iter()
        .map(|mark| mark.list.as_ref().unwrap().id)
        .collect();
    assert_eq!(ids.len(), 4);
    assert_eq!(ids[0], ids[1]);
    assert_eq!(ids[2], ids[3]);
    assert_ne!(ids[0], ids[2]);
    let mut rich = Some(rich);
    assert!(repair(&mut text, &mut rich, 0..0).is_some());
    assert_eq!(text, "5. Alpha\n6. Bravo\n5. Alpha\n9. Bravo\n");
}

#[test]
fn formatted_paste_in_manuscript_keeps_independent_groups_repairable() {
    let list = numbers(5);
    let (text, rich) = fixture(
        "\t5.\tAlpha\n\t9.\tBravo\n",
        &[(0, "\t5.\t", 0, &list), (1, "\t9.\t", 0, &list)],
    );
    let mut harness = EditorHarness::new("Intro\n".into(), None);
    harness.ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::new("test clipboard"),
            Some(crate::rich_clipboard::ManuscriptSelection {
                text: text.clone(),
                rich,
                word_selection: false,
                styles: Vec::new(),
            }),
        );
    });
    for offset in [6, 6 + text.len()] {
        harness.select(offset..offset);
        harness.run(vec![egui::Event::Paste(text.clone())], None);
    }
    assert_eq!(harness.item.text, format!("Intro\n{text}{text}"));
    harness.select(at(&harness.item.text, "Bravo"));
    let menu = harness.open_menu("Bravo").unwrap();
    harness.click(menu, egui::PointerButton::Primary);
    assert_eq!(
        harness.item.text,
        format!("Intro\n{}{text}", text.replace("9.", "6."))
    );
}

#[test]
fn editing_unframed_item_text_preserves_membership() {
    let list = numbers(3);
    let (mut text, mut rich) = fixture("Before\n8.\tItem", &[(1, "", 0, &list)]);
    let start = text.find("8.").unwrap();
    for (range, replacement) in [(start..start, "a"), (start..start + 1, "β")] {
        assert!(
            rich.as_mut()
                .unwrap()
                .reconcile_edit(&text, range.clone(), replacement)
        );
        text.replace_range(range, replacement);
        assert!(can_repair(&text, rich.as_ref(), start));
    }
    let edited = text.replace("β", "前β");
    rich.as_mut().unwrap().reconcile(&text, &edited);
    assert!(can_repair(&edited, rich.as_ref(), start));
    text = edited;
    let fragment = rich
        .as_ref()
        .unwrap()
        .clipboard_selection(&text, start..text.len())
        .unwrap();
    assert_eq!(fragment.list_prefixes()[0].range, 0..0);
    assert!(
        rich.as_ref()
            .unwrap()
            .clipboard_selection(&text, 0..start)
            .unwrap()
            .list_prefixes()
            .is_empty()
    );
    assert!(repair(&mut text, &mut rich, start..start).is_some());
    assert_eq!(text, "Before\n\t3.\t前β8.\tItem");
}

#[test]
fn toolbar_handles_tab_framed_and_unframed_list_items() {
    let list = numbers(5);
    let (text, rich) = fixture(
        "\t5.\tAlpha\n8.\tBravo",
        &[(0, "\t5.\t", 0, &list), (1, "", 0, &list)],
    );
    let (mut converted, mut converted_rich) = (text.clone(), rich.clone());
    assert!(super::apply(
        &mut converted,
        &mut converted_rich,
        0..text.len(),
        Command::Bullets
    ));
    assert_eq!(converted, "• Alpha\n• 8.\tBravo");

    let (mut removed, mut removed_rich) = (text.clone(), rich);
    assert!(super::apply(
        &mut removed,
        &mut removed_rich,
        0..text.len(),
        Command::Remove
    ));
    assert_eq!(removed, "Alpha\n8.\tBravo");
    assert!(removed_rich.unwrap().list_prefixes().is_empty());
}
