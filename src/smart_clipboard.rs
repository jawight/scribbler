use eframe::egui::{self, Id, Ui};
use scribbler::rich_text::{FormatChange, RichText};
use std::ops::Range;

pub(super) fn configure(ctx: &egui::Context, enabled: bool) {
    ctx.data_mut(|data| data.insert_temp(Id::new("smart copy/paste"), enabled));
}

fn enabled(ui: &Ui) -> bool {
    ui.data(|data| data.get_temp(Id::new("smart copy/paste")).unwrap_or(true))
}

pub(super) fn word_selection(ui: &Ui, id: Id) -> bool {
    egui::TextEdit::load_state(ui.ctx(), id).is_some_and(|state| state.cursor.is_word_selection())
}

pub(super) fn deletion(ui: &Ui, text: &str, range: Range<usize>) -> Range<usize> {
    if enabled(ui) && !range.is_empty() {
        #[cfg(test)]
        if let Some(range) =
            ui.data(|data| data.get_temp::<Range<usize>>(Id::new("test smart deletion")))
        {
            return range;
        }
        return native::deletion(text, range);
    }
    range
}

pub(super) fn cut_range(text: &str, range: Range<usize>, copied: bool) -> (Range<usize>, bool) {
    (
        text[..range.start].chars().count()..text[..range.end].chars().count(),
        copied,
    )
}

/// Pad an attributed clipboard fragment before the destination resolves its styles.
pub(super) fn pad(
    ui: &Ui,
    text: &str,
    range: Range<usize>,
    destination: Option<&RichText>,
    selection: &mut super::rich_clipboard::ManuscriptSelection,
) -> bool {
    if !enabled(ui) || !selection.word_selection || selection.text.is_empty() {
        return false;
    }
    let Some(rich) = &mut selection.rich else {
        return false;
    };
    let platform = || native::padding(text, range.clone(), &selection.text);
    #[cfg(test)]
    let (left, right) = ui
        .data(|data| data.get_temp::<(String, String)>(Id::new("test smart padding")))
        .unwrap_or_else(platform);
    #[cfg(not(test))]
    let (left, right) = platform();
    let padded = !left.is_empty() || !right.is_empty();
    if !right.is_empty() {
        let end = selection.text.len();
        let sample = selection.text.char_indices().next_back().unwrap().0;
        let format = rich.format_at(sample);
        let font = rich
            .fonts()
            .iter()
            .find(|span| span.range.contains(&sample))
            .cloned();
        rich.reconcile_edit(&selection.text, end..end, &right);
        selection.text.push_str(&right);
        let space = end..selection.text.len();
        rich.apply(&selection.text, space.clone(), FormatChange::Set(format));
        if let Some(font) = font {
            rich.apply_font(&selection.text, space, font.format);
        }
    }
    if !left.is_empty() {
        let paragraph_start = text[..range.start]
            .rfind('\n')
            .map_or(0, |offset| offset + 1);
        let sample = if range.is_empty() && range.start > paragraph_start {
            range.start - 1
        } else {
            range.start
        };
        let paragraph = rich.paragraph_style_at(0);
        rich.reconcile_edit(&selection.text, 0..0, &left);
        selection.text.insert_str(0, &left);
        if let Some(paragraph) = paragraph {
            rich.apply_paragraph_style(0, paragraph);
        }
        let space = 0..left.len();
        rich.apply(
            &selection.text,
            space.clone(),
            FormatChange::Set(
                destination.map_or_else(Default::default, |rich| rich.format_at(sample)),
            ),
        );
        if let Some(font) = destination.and_then(|rich| {
            rich.fonts()
                .iter()
                .find(|span| span.range.contains(&sample))
        }) {
            rich.apply_font(&selection.text, space, font.format.clone());
        }
    }
    padded
}

#[cfg(target_os = "macos")]
mod native {
    use objc2::{MainThreadMarker, class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::{NSRange, NSString};
    use std::ops::Range;

    fn with_view<T>(
        text: &str,
        range: Range<usize>,
        apply: impl FnOnce(&AnyObject, NSRange) -> T,
    ) -> Option<T> {
        let _main = MainThreadMarker::new()?;
        let start = text.get(..range.start)?.encode_utf16().count();
        let length = text.get(range)?.encode_utf16().count();
        let text = NSString::from_str(text);
        // SAFETY: the offscreen AppKit view is created and used on the main thread.
        unsafe {
            let view: Retained<AnyObject> = msg_send![class!(NSTextView), new];
            let _: () = msg_send![&*view, setString: &*text];
            let _: () = msg_send![&*view, setSmartInsertDeleteEnabled: true];
            Some(apply(&view, NSRange::new(start, length)))
        }
    }

    pub(super) fn padding(text: &str, range: Range<usize>, paste: &str) -> (String, String) {
        with_view(text, range, |view, range| {
            let paste = NSString::from_str(paste);
            // SAFETY: NSTextView writes the optional NSStrings to autoreleasing out parameters.
            unsafe {
                let mut left: Option<Retained<NSString>> = None;
                let mut right: Option<Retained<NSString>> = None;
                let _: () = msg_send![
                    view, smartInsertForString: &*paste, replacingRange: range,
                    beforeString: Some(&mut left), afterString: Some(&mut right)
                ];
                (
                    left.map_or_else(String::new, |s| s.to_string()),
                    right.map_or_else(String::new, |s| s.to_string()),
                )
            }
        })
        .unwrap_or_default()
    }

    pub(super) fn deletion(text: &str, range: Range<usize>) -> Range<usize> {
        let Some(native) = with_view(text, range.clone(), |view, range| {
            // SAFETY: the selector takes and returns an NSRange.
            unsafe { msg_send![view, smartDeleteRangeForProposedRange: range] }
        }) else {
            return range;
        };
        let native: NSRange = native;
        let byte_index = |offset| {
            let mut utf16 = 0;
            text.char_indices()
                .chain(std::iter::once((text.len(), '\0')))
                .find_map(|(byte, ch)| {
                    let found = (utf16 == offset).then_some(byte);
                    utf16 += ch.len_utf16();
                    found
                })
        };
        if let Some(start) = byte_index(native.location)
            && let Some(end) = native
                .location
                .checked_add(native.length)
                .and_then(byte_index)
            && start <= range.start
            && end >= range.end
        {
            return start..end;
        }
        range
    }
}

#[cfg(not(target_os = "macos"))]
mod native {
    use std::ops::Range;

    pub(super) fn padding(_: &str, _: Range<usize>, _: &str) -> (String, String) {
        Default::default()
    }

    pub(super) fn deletion(_: &str, range: Range<usize>) -> Range<usize> {
        range
    }
}

use super::rich_clipboard::{self, ManuscriptSelection};
use scribbler::rich_text::NamedStyle;

pub(super) struct Edit {
    pub selection: Range<usize>,
    pub paste: Option<ManuscriptSelection>,
    pub match_style: bool,
    pub padded: bool,
    pub deletion: Option<Range<usize>>,
    pub cut: Option<(Range<usize>, bool)>,
}

impl Edit {
    pub fn matches(&self, before: &str, after: &str) -> bool {
        let range = self.deletion.as_ref().unwrap_or(&self.selection);
        let replacement = self.paste.as_ref().map_or("", |paste| paste.text.as_str());
        before
            .get(..range.start)
            .zip(before.get(range.end..))
            .is_some_and(|(prefix, suffix)| {
                after
                    .strip_prefix(prefix)
                    .and_then(|rest| rest.strip_suffix(suffix))
                    == Some(replacement)
            })
    }

    pub fn apply_rich(&self, before: &str, rich: Option<&RichText>) -> RichText {
        let mut result = rich.cloned().unwrap_or_default();
        if let Some(paste) = &self.paste {
            let mut text = before.to_owned();
            let start = before[..self.selection.start]
                .rfind('\n')
                .map_or(0, |offset| offset + 1);
            let paragraph = result.paragraph_style_at(start).unwrap_or_default();
            result.replace_from_clipboard(
                &mut text,
                self.selection.clone(),
                &paste.text,
                paste.rich.clone(),
                paragraph,
                self.match_style,
            );
        } else if let Some(range) = &self.deletion {
            result.reconcile_edit(before, range.clone(), "");
        }
        result
    }
}

pub(super) fn copy_event(ui: &Ui) -> Option<(usize, bool)> {
    ui.input(|input| {
        let mut events = input
            .events
            .iter()
            .enumerate()
            .filter_map(|(index, event)| match event {
                egui::Event::Copy => Some((index, false)),
                egui::Event::Cut => Some((index, true)),
                _ => None,
            });
        let event = events.next()?;
        events.next().is_none().then_some(event)
    })
}

pub(super) fn prepare(
    ui: &Ui,
    id: Id,
    text: &str,
    rich: Option<&RichText>,
    match_style_menu: bool,
    styles: &[NamedStyle],
) -> Option<Edit> {
    if !ui.is_enabled() || !ui.memory(|memory| memory.has_focus(id)) {
        return None;
    }
    let range =
        super::rich_view::cursor_bytes(ui.ctx(), id, text).unwrap_or(text.len()..text.len());
    if let Some((index, cut)) = copy_event(ui)
        && !range.is_empty()
    {
        let word = word_selection(ui, id);
        let fragment = rich.and_then(|rich| rich.clipboard_selection(text, range.clone()));
        let copied = (word
            || fragment
                .as_ref()
                .is_some_and(|rich| *rich != RichText::default()))
            && rich_clipboard::copy_manuscript(&ManuscriptSelection {
                word_selection: word,
                text: text[range.clone()].to_owned(),
                rich: fragment.or_else(|| word.then(RichText::default)),
                styles: styles.to_vec(),
            });
        if cut {
            let deletion = deletion(ui, text, range.clone());
            return Some(Edit {
                selection: range,
                paste: None,
                match_style: false,
                padded: false,
                cut: Some(cut_range(text, deletion.clone(), copied)),
                deletion: Some(deletion),
            });
        }
        if copied {
            ui.input_mut(|input| {
                input.events.remove(index);
            });
        }
        return None;
    }

    let existing = ui.input(|input| {
        let mut events = input
            .events
            .iter()
            .enumerate()
            .filter_map(|(index, event)| match event {
                egui::Event::Paste(text) => Some((index, text.clone())),
                _ => None,
            });
        let event = events.next()?;
        events.next().is_none().then_some(event)
    });
    let modifiers = ui.input(|input| input.modifiers);
    let match_style = match_style_menu || (modifiers.mac_cmd && modifiers.alt && modifiers.shift);
    let fallback = match_style_menu
        .then(String::new)
        .or_else(|| existing.as_ref().map(|(_, text)| text.clone()))?;
    let Some(mut selection) = read_clipboard(ui, match_style, &fallback) else {
        if let Some((index, _)) = existing {
            ui.input_mut(|input| {
                input.events.remove(index);
            });
        }
        return None;
    };
    let padded = if !match_style {
        if let Some(fragment) = &mut selection.rich {
            fragment.resolve_clipboard_styles(&selection.styles, styles);
        }
        pad(ui, text, range.clone(), rich, &mut selection)
    } else {
        false
    };
    ui.input_mut(|input| {
        let paste = egui::Event::Paste(selection.text.clone());
        if let Some((index, _)) = existing {
            input.events[index] = paste;
        } else {
            input.events.push(paste);
        }
    });
    Some(Edit {
        selection: range,
        paste: Some(selection),
        match_style,
        padded,
        deletion: None,
        cut: None,
    })
}

fn read_clipboard(_ui: &Ui, match_style: bool, fallback: &str) -> Option<ManuscriptSelection> {
    #[cfg(test)]
    if let Some(result) =
        _ui.data(|data| data.get_temp::<Option<ManuscriptSelection>>(Id::new("test clipboard")))
    {
        return if match_style {
            result.map(|mut selection| {
                selection.rich = None;
                selection.word_selection = false;
                selection
            })
        } else {
            result
        };
    }
    rich_clipboard::read_manuscript(match_style, fallback)
}

pub(super) fn history_action(ui: &Ui, id: Id) -> Option<&'static str> {
    (ui.is_enabled() && ui.memory(|memory| memory.has_focus(id)))
        .then(|| {
            ui.input(|input| {
                input.events.iter().find_map(|event| match event {
                    egui::Event::Cut => Some("Cut"),
                    egui::Event::Paste(_) => Some("Paste"),
                    _ => None,
                })
            })
        })
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::text::{CCursor, CCursorRange};

    fn select(ctx: &egui::Context, id: Id, range: Range<usize>) {
        let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(range.end),
            CCursor::new(range.start),
        )));
        state.store(ctx, id);
        ctx.memory_mut(|memory| memory.request_focus(id));
    }

    fn clipboard(text: &str, word: bool) -> ManuscriptSelection {
        ManuscriptSelection {
            text: text.into(),
            word_selection: word,
            rich: Some(RichText::default()),
            styles: Vec::new(),
        }
    }

    fn input(event: egui::Event) -> egui::RawInput {
        egui::RawInput {
            events: vec![event],
            ..Default::default()
        }
    }

    #[test]
    fn scs_t01_shared_preference_default_and_reopen() {
        use scribbler::preferences::Preferences;
        let mut preferences: Preferences = serde_json::from_str("{}").unwrap();
        assert!(preferences.smart_copy_paste);
        preferences.smart_copy_paste = false;
        let directory = std::env::temp_dir().join(format!("scribbler-scs-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("preferences.json");
        preferences.write(&path).unwrap();
        let reopened = Preferences::read(&path).unwrap();
        std::fs::remove_dir_all(directory).unwrap();
        assert!(!reopened.smart_copy_paste);

        let ctx = egui::Context::default();
        for setting in [true, reopened.smart_copy_paste] {
            configure(&ctx, setting);
            let _ = ctx.run_ui(Default::default(), |ui| {
                assert_eq!(enabled(ui), setting);
            });
        }
    }

    #[test]
    fn scs_t02_word_provenance_repeat_cross_editor_and_toggle() {
        let ctx = egui::Context::default();
        for (enabled, word, expected) in [
            (true, true, " two "),
            (true, false, "two"),
            (false, true, "two"),
        ] {
            configure(&ctx, enabled);
            ctx.data_mut(|data| {
                data.insert_temp(
                    Id::new("test smart padding"),
                    (" ".to_owned(), " ".to_owned()),
                );
                data.insert_temp(Id::new("test clipboard"), Some(clipboard("two", word)));
            });
            for id in [
                Id::new("manuscript"),
                Id::new("composition"),
                Id::new("other window"),
            ] {
                select(&ctx, id, 3..3);
                let _ = ctx.run_ui(input(egui::Event::Paste("two".into())), |ui| {
                    let edit = prepare(ui, id, "onethree", None, false, &[]).unwrap();
                    assert_eq!(edit.paste.unwrap().text, expected);
                });
            }
        }
    }

    #[test]
    fn scs_t03_unicode_boundary_results_and_disabled_gate() {
        let ctx = egui::Context::default();
        for (text, range, paste, sides, expected) in [
            ("(cat)", 1..4, "bird", ("", ""), "(bird)"),
            ("猫犬", 3..3, "鳥", ("", ""), "猫鳥犬"),
            ("one🌟two", 7..7, "é", (" ", " "), "one🌟 é two"),
            ("one two", 4..4, "\nbird\n", ("", ""), "one \nbird\ntwo"),
            ("a\tb", 2..2, "c", ("", " "), "a\tc b"),
        ] {
            ctx.data_mut(|data| {
                data.insert_temp(
                    Id::new("test smart padding"),
                    (sides.0.to_owned(), sides.1.to_owned()),
                )
            });
            for enabled in [true, false] {
                configure(&ctx, enabled);
                let _ = ctx.run_ui(Default::default(), |ui| {
                    let mut selection = clipboard(paste, true);
                    pad(ui, text, range.clone(), None, &mut selection);
                    let mut result = text.to_owned();
                    result.replace_range(range.clone(), &selection.text);
                    if enabled {
                        assert_eq!(result, expected);
                    } else {
                        assert_eq!(selection.text, paste);
                    }
                });
            }
        }
    }

    #[test]
    fn scs_t04_spacers_use_typing_and_final_source_character_style() {
        let ctx = egui::Context::default();
        let mut source = clipboard("bé", true);
        let rich = source.rich.as_mut().unwrap();
        rich.apply(
            "bé",
            1..3,
            FormatChange::Set(scribbler::rich_text::CharacterFormat {
                bold: true,
                ..Default::default()
            }),
        );
        let mut destination = RichText::default();
        destination.apply(
            "catdog",
            0..3,
            FormatChange::Set(scribbler::rich_text::CharacterFormat {
                italic: true,
                ..Default::default()
            }),
        );
        ctx.data_mut(|data| {
            data.insert_temp(
                Id::new("test smart padding"),
                (" ".to_owned(), " ".to_owned()),
            )
        });
        let _ = ctx.run_ui(Default::default(), |ui| {
            assert!(pad(ui, "catdog", 3..3, Some(&destination), &mut source));
            assert_eq!(source.text, " bé ");
            let edit = Edit {
                selection: 3..3,
                paste: Some(source.clone()),
                match_style: false,
                padded: true,
                deletion: None,
                cut: None,
            };
            let rich = edit.apply_rich("catdog", Some(&destination));
            assert!(rich.format_at(3).italic);
            assert!(!rich.format_at(4).italic);
            assert!(rich.format_at(5).bold);
            assert!(rich.format_at(7).bold);
        });
        let id = Id::new("match style");
        select(&ctx, id, 3..3);
        ctx.data_mut(|data| {
            data.insert_temp(Id::new("test clipboard"), Some(clipboard("bé", true)))
        });
        let _ = ctx.run_ui(
            egui::RawInput {
                modifiers: egui::Modifiers::MAC_CMD | egui::Modifiers::SHIFT | egui::Modifiers::ALT,
                ..input(egui::Event::Paste("bé".into()))
            },
            |ui| {
                let edit = prepare(ui, id, "catdog", Some(&destination), false, &[]).unwrap();
                assert_eq!(edit.paste.as_ref().unwrap().text, "bé");
                assert!(
                    edit.apply_rich("catdog", Some(&destination))
                        .format_at(3)
                        .italic
                );
            },
        );
    }

    #[test]
    fn scs_t05_cut_keeps_payload_separate_from_expanded_deletion() {
        let ctx = egui::Context::default();
        let id = Id::new("smart cut");
        for (range, proposed, expected, caret) in [
            (4..7, 3_usize..7, "cat fin", 3),
            (4..6, 4..6, "cat g fin", 4),
            (3..8, 3..8, "catfin", 3),
        ] {
            for enabled in [true, false] {
                configure(&ctx, enabled);
                ctx.data_mut(|data| {
                    data.insert_temp(Id::new("test smart deletion"), proposed.clone())
                });
                select(&ctx, id, range.clone());
                let mut text = "cat dog fin".to_owned();
                let selected = text[range.clone()].to_owned();
                let output = ctx.run_ui(input(egui::Event::Cut), |ui| {
                    let edit = prepare(ui, id, &text, None, false, &[]).unwrap();
                    let result = egui::TextEdit::multiline(&mut text)
                        .id(id)
                        .clipboard_cut(edit.cut)
                        .show(ui);
                    assert_eq!(
                        result.cursor_range.unwrap().primary.index,
                        if enabled { caret } else { range.start }
                    );
                });
                assert!(
                    output
                        .platform_output
                        .commands
                        .contains(&egui::OutputCommand::CopyText(selected))
                );
                if enabled {
                    assert_eq!(text, expected);
                } else {
                    let mut exact = "cat dog fin".to_owned();
                    exact.replace_range(range.clone(), "");
                    assert_eq!(text, exact);
                }
            }
        }
    }

    #[test]
    fn scs_t06_empty_rejected_and_undo_redo() {
        let ctx = egui::Context::default();
        let id = Id::new("history");
        let mut text = "catdog".to_owned();
        select(&ctx, id, 3..3);
        ctx.data_mut(|data| {
            data.insert_temp(Id::new("test clipboard"), None::<ManuscriptSelection>)
        });
        let _ = ctx.run_ui(input(egui::Event::Paste("".into())), |ui| {
            assert!(prepare(ui, id, &text, None, false, &[]).is_none());
        });
        let _ = ctx.run_ui(input(egui::Event::Paste("bird".into())), |ui| {
            ui.disable();
            assert!(prepare(ui, id, &text, None, false, &[]).is_none());
            egui::TextEdit::multiline(&mut text).id(id).show(ui);
        });
        assert_eq!(text, "catdog");
        select(&ctx, id, 3..3);
        let _ = ctx.run_ui(Default::default(), |ui| {
            egui::TextEdit::multiline(&mut text)
                .id(id)
                .clipboard_undo(true)
                .show(ui);
        });
        let _ = ctx.run_ui(input(egui::Event::Text("s".into())), |ui| {
            egui::TextEdit::multiline(&mut text)
                .id(id)
                .clipboard_undo(true)
                .show(ui);
        });
        ctx.data_mut(|data| {
            data.insert_temp(Id::new("test clipboard"), Some(clipboard("bird", true)));
            data.insert_temp(
                Id::new("test smart padding"),
                (" ".to_owned(), " ".to_owned()),
            );
        });
        let before = text.clone();
        let _ = ctx.run_ui(input(egui::Event::Paste("bird".into())), |ui| {
            prepare(ui, id, &text, None, false, &[]).unwrap();
            egui::TextEdit::multiline(&mut text)
                .id(id)
                .clipboard_undo(true)
                .show(ui);
        });
        assert_eq!(text, "cats bird dog");
        let state = egui::TextEdit::load_state(&ctx, id).unwrap();
        let current = (state.cursor.char_range().unwrap(), text);
        let mut history = state.undoer();
        let previous = history.undo(&current).unwrap().clone();
        assert_eq!(previous.1, before);
        assert_eq!(previous.0.primary.index, 4);
        assert_eq!(history.undo(&previous).unwrap().1, "catdog");
        let redo_previous = history
            .redo(&(CCursorRange::one(CCursor::new(3)), "catdog".to_owned()))
            .unwrap()
            .clone();
        assert_eq!(history.redo(&redo_previous).unwrap(), &current);
    }
}
