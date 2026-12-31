use super::{DelimiterRun, apply_custom_characters, byte_at, paragraph_start, store_caret};
use eframe::egui::{Id, TextEdit, Ui};
use scribbler::{
    project::Item,
    rich_text::{FontFormat, FormatChange},
    scriptwriting::{Element, ScriptDocument, ScriptFormat},
};

pub(crate) const ACTION: &str = "Paste as Screenplay";
pub(crate) const COMMAND: &str = "Paste Plain Text as Screenplay";

pub(crate) fn queue(ui: &Ui, body: Id) {
    ui.memory_mut(|memory| memory.request_focus(body));
    ui.data_mut(|data| data.insert_temp(body.with(COMMAND), true));
    ui.ctx().request_repaint();
}

pub(crate) fn take_request(ui: &Ui, body: Id) -> bool {
    ui.data_mut(|data| data.remove_temp::<bool>(body.with(COMMAND))) == Some(true)
}

impl super::ScriptView {
    pub(crate) fn paste_screenplay(
        &mut self,
        ui: &Ui,
        body: Id,
        item: &mut Item,
        format: &ScriptFormat,
    ) -> bool {
        self.replace_from_clipboard(
            ui,
            body,
            item,
            format,
            crate::rich_clipboard::read_text(),
            crate::beep,
        )
    }

    fn replace_from_clipboard(
        &mut self,
        ui: &Ui,
        body: Id,
        item: &mut Item,
        format: &ScriptFormat,
        plain: Option<String>,
        beep: impl FnOnce(),
    ) -> bool {
        let Some(plain) = plain.filter(|plain| !plain.is_empty()) else {
            beep();
            return false;
        };
        if !ui.is_enabled() || !ui.memory(|memory| memory.has_focus(body)) {
            return false;
        }
        let Some(script) = item.script.as_mut().filter(|script| script.enabled()) else {
            return false;
        };
        let Some(mut state) = TextEdit::load_state(ui.ctx(), body) else {
            return false;
        };
        let Some(selection) = state.cursor.char_range() else {
            return false;
        };
        let before_cursor = selection;
        let selection = selection.as_sorted_char_range();
        if selection.end > item.text.chars().count() {
            return false;
        }
        let range = byte_at(&item.text, selection.start)..byte_at(&item.text, selection.end);
        let converted = convert(&plain);
        if converted.text.is_empty() {
            return false;
        }

        let mut before = super::ScriptEditState::capture(
            &item.text,
            item.rich_text.as_ref(),
            script,
            self.plain_caret.get(&body).copied(),
        );
        before.screenplay_cursor = Some(before_cursor);
        let rich = item.rich_text.get_or_insert_with(Default::default);
        let start = paragraph_start(&item.text, range.start);
        let row = item.text[..start]
            .bytes()
            .filter(|&byte| byte == b'\n')
            .count();
        rich.reconcile_edit(&item.text, range.clone(), &converted.text);
        script.replace_at(&item.text, range.clone(), &converted.text, Element::Action);
        item.text.replace_range(range.clone(), &converted.text);

        let font = converted
            .indented
            .then(crate::rich_view::screenplay_paste_font);
        let mut at = range.start;
        for (index, line) in converted.text.split('\n').enumerate() {
            let role = converted.script.kind(index);
            let kind = project_role(format, role);
            let style_at = if index == 0 { start } else { at };
            let characters = at..at + line.len();
            script.set_kind(row + index, kind, &item.text);
            let mapped_format = if format.is_custom() && kind == role {
                ScriptFormat::fallback_screenplay()
            } else {
                format
            };
            rich.apply_paragraph_style(style_at, mapped_format.paragraph_format(kind));
            if let Some(font) = font.as_ref() {
                rich.apply_font(
                    &item.text,
                    characters.clone(),
                    FontFormat {
                        family: font.clone(),
                        half_points: 24,
                    },
                );
            }
            if let Some(custom) = mapped_format.custom_element(kind) {
                let delimiter = &custom.details.style_delimiter;
                if let Some(boundary) = (!delimiter.is_empty())
                    .then(|| line.find(delimiter))
                    .flatten()
                {
                    let suffix = at + boundary + delimiter.len();
                    apply_custom_characters(
                        rich,
                        &item.text,
                        at..at + boundary,
                        custom,
                        DelimiterRun::Prefix,
                    );
                    apply_custom_characters(
                        rich,
                        &item.text,
                        at + boundary..suffix,
                        custom,
                        DelimiterRun::Marker,
                    );
                    apply_custom_characters(
                        rich,
                        &item.text,
                        suffix..characters.end,
                        custom,
                        DelimiterRun::Suffix,
                    );
                } else {
                    apply_custom_characters(
                        rich,
                        &item.text,
                        characters.clone(),
                        custom,
                        DelimiterRun::Prefix,
                    );
                }
                rich.apply(
                    &item.text,
                    characters,
                    FormatChange::Foreground(custom.details.foreground),
                );
            } else {
                rich.apply(
                    &item.text,
                    characters,
                    FormatChange::Italic(mapped_format.element(kind).italic),
                );
            }
            at += line.len() + 1;
        }
        let changed =
            item.text != before.text || item.rich_text != before.rich || *script != before.script;
        if changed {
            let after = item.text[..range.start + converted.text.len()]
                .chars()
                .count();
            let after_cursor =
                eframe::egui::text::CCursorRange::one(eframe::egui::text::CCursor::new(after));
            let mut undoer = state.undoer();
            undoer.add_undo(&(before_cursor, before.text.clone()));
            undoer.add_undo(&(after_cursor, item.text.clone()));
            state.set_undoer(undoer);
            store_caret(ui, body, state, after);
            let mut after =
                super::ScriptEditState::capture(&item.text, item.rich_text.as_ref(), script, None);
            after.screenplay_cursor = Some(after_cursor);
            self.remember_text_edit(body, before, after);
            self.plain_caret.remove(&body);
            ui.data_mut(|data| data.remove::<(usize, Element)>(body.with("script typing role")));
        }
        changed
    }
}

fn project_role(format: &ScriptFormat, role: Element) -> Element {
    let aliases: &[&str] = match role {
        Element::Scene => &["Scene", "Slugline", "Slug Line"],
        Element::Action => &["Scene Action", "Description"],
        Element::Character => &["Character Name", "Character Cue"],
        Element::Dialogue => &["Dialog"],
        Element::Parenthetical => &["Parentheses", "Parenthetical Direction"],
        Element::Transition => &[],
        Element::Shot => &["Camera Shot"],
        _ => &[],
    };
    let ordered = format.ordered_elements();
    ordered
        .iter()
        .copied()
        .find(|&kind| format.label(kind).trim().eq_ignore_ascii_case(role.label()))
        .or_else(|| {
            ordered.iter().copied().find(|&kind| {
                let label = format.label(kind).trim();
                aliases
                    .iter()
                    .any(|alias| label.eq_ignore_ascii_case(alias))
            })
        })
        .unwrap_or(role)
}

struct Conversion {
    text: String,
    script: ScriptDocument,
    indented: bool,
}

fn convert(plain: &str) -> Conversion {
    let normalized = plain.replace("\r\n", "\n").replace('\r', "\n");
    let indented = normalized
        .split('\n')
        .any(|line| line.starts_with(' ') && !line.trim().is_empty());
    let (script, text) = if indented {
        convert_indented(&normalized)
    } else {
        ScriptDocument::from_fountain(&fountain_source(&normalized))
    };
    Conversion {
        text,
        script,
        indented,
    }
}

fn convert_indented(source: &str) -> (ScriptDocument, String) {
    let mut runs = Vec::<(usize, String)>::new();
    let mut prior = None;
    for line in source.split('\n') {
        let text = line.trim();
        if text.is_empty() {
            prior = None;
            continue;
        }
        let indent = line[..line.len() - line.trim_start().len()].chars().count();
        if prior == Some(indent)
            && let Some((_, run)) = runs.last_mut()
        {
            run.push(' ');
            run.push_str(text);
        } else {
            runs.push((indent, text.to_owned()));
        }
        prior = Some(indent);
    }
    let minimum = runs
        .iter()
        .map(|(indent, _)| *indent)
        .min()
        .unwrap_or_default();
    let roles: Vec<_> = runs
        .iter()
        .map(|(indent, text)| indentation_role(*indent == minimum, text))
        .collect();
    let text = runs
        .into_iter()
        .map(|(_, run)| run)
        .collect::<Vec<_>>()
        .join("\n");
    let script = ScriptDocument::from_body(&text);
    let mut script = script;
    for (index, role) in roles.into_iter().enumerate() {
        script.set_kind(index, role, &text);
    }
    (script, text)
}

fn indentation_role(minimum: bool, text: &str) -> Element {
    let uppercase = text == text.to_uppercase();
    if minimum {
        const HEADINGS: &[&str] = &["INT.", "EXT.", "I/E", "FADE IN:", "FULL SHOT", "P.O.V."];
        const TIMES: &[&str] = &[
            "- DAY",
            "- NIGHT",
            "- MORNING",
            "- AFTERNOON",
            "- EVENING",
            "- LATER",
            "- MOMENTS LATER",
            "- CONTINUOUS",
            "- THE NEXT DAY",
        ];
        if !uppercase {
            Element::Action
        } else if HEADINGS.iter().any(|prefix| text.starts_with(prefix))
            || TIMES.iter().any(|suffix| text.ends_with(suffix))
        {
            Element::Scene
        } else {
            Element::Shot
        }
    } else if uppercase {
        if text.ends_with(['.', ':']) {
            Element::Transition
        } else {
            Element::Character
        }
    } else if parenthetical(text) {
        Element::Parenthetical
    } else {
        Element::Dialogue
    }
}

fn fountain_source(source: &str) -> String {
    let mut output = String::new();
    let mut previous_empty = false;
    let mut previous_cue = false;
    for line in source.split('\n') {
        if line.is_empty() && previous_empty {
            return source.to_owned();
        }
        previous_empty = line.is_empty();
        let text = line.trim();
        if text.is_empty() {
            continue;
        }
        if !output.is_empty() {
            output.push('\n');
            if !previous_cue && !parenthetical(text) {
                output.push('\n');
            }
        }
        output.push_str(line);
        previous_cue = text == text.to_uppercase()
            && !["INT", "EXT", "EST", "I/E"]
                .iter()
                .any(|prefix| text.starts_with(prefix))
            && !text.ends_with(['.', ':'])
            && !text.contains("--");
    }
    output
}

fn parenthetical(text: &str) -> bool {
    text.starts_with('(') && text.ends_with(')')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Workspace,
        rich_view::{TextHistory, TextSnapshot},
    };
    use eframe::egui;
    use scribbler::{
        project::Kind,
        rich_text::ParagraphFormat,
        scriptwriting::{CustomElement, CustomElementDetails, ElementFormat},
    };
    use std::{cell::Cell, ops::Range};

    fn roles(conversion: &Conversion) -> Vec<Element> {
        conversion
            .text
            .split('\n')
            .enumerate()
            .map(|(row, _)| conversion.script.kind(row))
            .collect()
    }

    #[test]
    fn pss_t01_indented_roles() {
        let converted = convert(
            "INT. HOUSE - DAY\n\nRain falls.\nThe door swings.\n        ADA\n    (quietly)\n  Someone came.\n      CUT TO:\nCLOSE ON THE DOOR",
        );
        assert!(converted.indented);
        assert_eq!(
            converted.text,
            "INT. HOUSE - DAY\nRain falls. The door swings.\nADA\n(quietly)\nSomeone came.\nCUT TO:\nCLOSE ON THE DOOR"
        );
        assert_eq!(roles(&converted), Element::SCREENPLAY);
    }

    #[test]
    fn pss_t02_fountain_spacing_forced_cue_and_original_spacing() {
        let source = "INT. HOUSE - DAY\nRain falls.\nADA\n(quietly)\nSomeone came.\nCUT TO:";
        let conventional =
            "INT. HOUSE - DAY\n\nRain falls.\n\nADA\n(quietly)\nSomeone came.\n\nCUT TO:";
        let kept = conventional.replacen("\n\n", "\n\n\n", 1);
        let prepared =
            "INT. HOUSE - DAY\n\nRain falls.\n\nADA\n(quietly)\n\nSomeone came.\n\nCUT TO:";
        assert_eq!(fountain_source(source), prepared);
        assert_eq!(fountain_source(conventional), prepared);
        assert_eq!(fountain_source(&kept), kept);
        let result = convert(source);
        assert!(!result.indented);
        assert_eq!(result.text, prepared);
        assert_eq!(
            roles(&result),
            [
                Element::Scene,
                Element::Action,
                Element::Action,
                Element::Action,
                Element::Character,
                Element::Parenthetical,
                Element::Action,
                Element::Action,
                Element::Action,
                Element::Transition,
            ]
        );
        let preserved = convert(&kept);
        assert_eq!(preserved.text, kept);
        assert!(roles(&preserved).contains(&Element::Dialogue));
        let forced = convert(&source.replace("ADA", "@Ada"));
        assert!(forced.text.contains("\nAda\n(quietly)"));
        assert!(!forced.text.contains('@'));
        assert!(roles(&forced).contains(&Element::Character));
    }

    #[test]
    fn pss_t03_switch_join_separators_and_unusual_input() {
        let tab = convert("\tINT. ROOM - NIGHT\n\tThere is a chair.");
        assert!(!tab.indented);
        assert_eq!(
            roles(&tab),
            [Element::Scene, Element::Action, Element::Action]
        );
        let joined = convert("  one\n  two\n three");
        assert!(joined.indented);
        assert_eq!(joined.text, "one two\nthree");
        for separator in ["", " \t "] {
            let split = convert(&format!("  one\n{separator}\n  two\n three"));
            assert_eq!(split.text, "one\ntwo\nthree");
            assert_eq!(
                roles(&split),
                [Element::Dialogue, Element::Dialogue, Element::Action]
            );
        }
        let whitespace = convert(" \t ");
        assert!(!whitespace.indented);
        assert!(whitespace.text.is_empty());
        let uncased = convert("中文\n  日本語");
        assert_eq!(roles(&uncased), [Element::Shot, Element::Character]);
        let punctuation = convert("?!\n  ...");
        assert_eq!(roles(&punctuation), [Element::Shot, Element::Transition]);
    }

    fn prepare(
        ui: &Ui,
        item: &mut Item,
        format: &ScriptFormat,
        text: &str,
        selection: Range<usize>,
    ) -> Id {
        item.text = text.to_owned();
        item.set_script_mode(true, format);
        let body = Id::new(("body", item.id, false));
        let mut state = egui::text_edit::TextEditState::default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(selection.start),
                egui::text::CCursor::new(selection.end),
            )));
        state.store(ui.ctx(), body);
        ui.memory_mut(|memory| memory.request_focus(body));
        body
    }

    #[test]
    fn pss_t04_project_formats_alias_and_default() {
        let format = ScriptFormat::custom(
            "Alias test".into(),
            vec![CustomElement {
                id: 10,
                label: "Slug Line".into(),
                shortcut: None,
                rules: ElementFormat::new(0, false, Element::Action, Element::Action),
                paragraph: ParagraphFormat {
                    left_inset_twips: 1234,
                    ..Default::default()
                },
                details: CustomElementDetails {
                    font_family: Some("Helvetica".into()),
                    font_size_half_points: Some(34),
                    ..Default::default()
                },
            }],
        )
        .unwrap();
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(Default::default(), |ui| {
            let mut editor = super::super::ScriptView::default();
            for text in ["INT. ROOM - DAY", " INT. ROOM - DAY\n   CUT TO:"] {
                let mut item = Item::new("Script", Kind::Text);
                let body = prepare(ui, &mut item, &format, "", 0..0);
                assert!(editor.replace_from_clipboard(
                    ui,
                    body,
                    &mut item,
                    &format,
                    Some(text.into()),
                    || panic!("unexpected alert")
                ));
                let rich = item.rich_text.as_ref().unwrap();
                let script = item.script.as_ref().unwrap();
                assert_eq!(script.kind(0), Element::Custom(10));
                assert_eq!(rich.paragraph_style_at(0).unwrap().left_inset_twips, 1234);
                assert_eq!(rich.fonts()[0].format.family, "Helvetica");
                assert_eq!(rich.fonts()[0].format.half_points, 34);
                if text.starts_with(' ') {
                    let start = "INT. ROOM - DAY\n".len();
                    assert_eq!(script.kind(1), Element::Transition);
                    assert_eq!(
                        rich.paragraph_style_at(start),
                        Some(
                            ScriptFormat::fallback_screenplay()
                                .paragraph_format(Element::Transition)
                        )
                    );
                    assert_eq!(rich.fonts()[1].format.half_points, 24);
                    assert_eq!(
                        rich.fonts()[1].format.family,
                        crate::rich_view::screenplay_paste_font()
                    );
                }
            }
        });
    }

    #[test]
    fn pss_t05_plain_selection_rejection_history_and_focus() {
        let format = ScriptFormat::default();
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(Default::default(), |ui| {
            let mut workspace = Workspace::blank();
            let doc = workspace.selected.unwrap();
            let text = "START\nSelected\nEND";
            let selection = 6..14;
            let body = prepare(
                ui,
                workspace.project.get_mut(doc).unwrap(),
                &format,
                text,
                selection.clone(),
            );
            workspace.completion.track_editor(doc, body);
            assert_eq!(workspace.screenplay_paste_target(ui), Some(body));
            queue(ui, body);
            assert!(take_request(ui, body));
            assert!(!take_request(ui, body));

            let item = workspace.project.get_mut(doc).unwrap();
            let before = TextSnapshot::capture(ui.ctx(), body, item);
            let editor = &mut workspace.script_view;
            let alerts = Cell::new(0);
            for plain in [None, Some(String::new())] {
                assert!(
                    !editor.replace_from_clipboard(ui, body, item, &format, plain, || alerts
                        .set(alerts.get() + 1))
                );
                assert_eq!(item.text, text);
            }
            assert_eq!(alerts.get(), 2);
            ui.add_enabled_ui(false, |disabled| {
                assert!(!editor.replace_from_clipboard(
                    disabled,
                    body,
                    item,
                    &format,
                    Some(" INT. ROOM - DAY".into()),
                    || panic!("unexpected alert")
                ));
            });
            assert_eq!(item.text, text);
            let plain = Some("INT. ROOM - DAY".into());
            assert!(
                editor.replace_from_clipboard(ui, body, item, &format, plain, || panic!(
                    "unexpected alert"
                ))
            );
            assert_eq!(item.text, "START\nINT. ROOM - DAY\nEND");
            let caret = || {
                TextEdit::load_state(ui.ctx(), body)
                    .unwrap()
                    .cursor
                    .char_range()
                    .unwrap()
                    .as_sorted_char_range()
            };
            assert_eq!(caret(), 21..21);
            let mut history = TextHistory::default();
            history.record_action(ui, body, item, before, Some(ACTION));
            assert_eq!(history.action(item, false), Some(ACTION));
            assert!(history.replay(ui, body, item, false));
            assert_eq!(item.text, text);
            assert_eq!(caret(), selection);
            assert!(!history.can_replay(item, false));
            assert!(history.replay(ui, body, item, true));
            assert_eq!(item.text, "START\nINT. ROOM - DAY\nEND");
            assert_eq!(caret(), 21..21);
            assert_eq!(item.script.as_ref().unwrap().kind(1), Element::Scene);

            item.set_script_mode(false, &format);
            assert_eq!(workspace.screenplay_paste_target(ui), None);
        });
    }
    #[test]
    fn pss_t05_native_history_keeps_previous_edits() {
        use eframe::egui::{Event, Key, Modifiers};
        let format = ScriptFormat::default();
        let ctx = egui::Context::default();
        let mut item = Item::new("Script", Kind::Text);
        let mut editor = super::super::ScriptView::default();
        let initial = "START\n\nEND";
        let original = "START\nSelected\nEND";
        let pasted = "START\nINT. ROOM - DAY\nEND";
        let body = Id::new(("body", item.id, false));
        let _ = ctx.run_ui(Default::default(), |ui| {
            assert_eq!(prepare(ui, &mut item, &format, original, 6..14), body);
            let mut state = TextEdit::load_state(ui.ctx(), body).unwrap();
            let mut undoer = state.undoer();
            undoer.add_undo(&(
                egui::text::CCursorRange::one(egui::text::CCursor::new(6)),
                initial.to_owned(),
            ));
            state.set_undoer(undoer);
            state.store(ui.ctx(), body);
            assert!(editor.replace_from_clipboard(
                ui,
                body,
                &mut item,
                &format,
                Some("INT. ROOM - DAY".into()),
                || panic!("unexpected alert")
            ));
            assert_eq!(
                editor.screenplay_history_action(ui.ctx(), body, &item, false),
                Some(ACTION)
            );
        });
        for (redo, expected, expected_cursor) in [
            (false, original, 6..14),
            (false, initial, 6..6),
            (true, original, 6..14),
            (true, pasted, 21..21),
        ] {
            let _ = ctx.run_ui(
                egui::RawInput {
                    events: vec![Event::Key {
                        key: Key::Z,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: if redo {
                            Modifiers::COMMAND | Modifiers::SHIFT
                        } else {
                            Modifiers::COMMAND
                        },
                    }],
                    ..Default::default()
                },
                |ui| {
                    editor.draw(
                        ui,
                        &mut item,
                        &format,
                        false,
                        crate::rich_view::BodyView::Pane {
                            secondary: false,
                            scroll: Default::default(),
                            line_numbers: Default::default(),
                        },
                        |_, _| {},
                    );
                },
            );
            assert_eq!(item.text, expected);
            let cursor = TextEdit::load_state(&ctx, body)
                .unwrap()
                .cursor
                .char_range()
                .unwrap();
            assert_eq!(cursor.as_sorted_char_range(), expected_cursor);
            if expected == pasted {
                assert_eq!(item.script.as_ref().unwrap().kind(1), Element::Scene);
                assert!(item.rich_text.is_some());
            }
        }
    }
}
