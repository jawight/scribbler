use std::{
    cell::{Cell, RefCell},
    ptr,
    time::{SystemTime, UNIX_EPOCH},
};

use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, class, define_class, ffi, msg_send,
    rc::Retained, runtime::AnyObject, sel,
};
use objc2_app_kit::{NSResponder, NSSpellChecker, NSWindow};
use objc2_foundation::{NSRange, NSString, NSTextCheckingType};

use super::*;

thread_local! {
    static DICTIONARY_CHANGE: Cell<u64> = const { Cell::new(0) };
    static PANEL_OPENED: Cell<bool> = const { Cell::new(false) };
    static ACTIONS: RefCell<VecDeque<(isize, Target, PanelAction)>> = const { RefCell::new(VecDeque::new()) };
}

#[derive(Clone, Eq, PartialEq)]
pub(super) struct Revision {
    dictionary: u64,
    language: String,
    automatic: bool,
    panel_tick: u64,
}

#[derive(Default)]
pub(super) struct Service {
    tag: Option<isize>,
}

impl Drop for Service {
    fn drop(&mut self) {
        if let Some(tag) = self.tag {
            NSSpellChecker::sharedSpellChecker().closeSpellDocumentWithTag(tag);
            ACTIONS.with_borrow_mut(|actions| actions.retain(|(owner, _, _)| *owner != tag));
        }
    }
}

pub(super) enum PanelAction {
    Find,
    Change(String),
    Ignore(String),
}

struct Route {
    context: egui::Context,
    target: Target,
    tag: isize,
}

#[derive(Default)]
struct ResponderState(RefCell<Option<Route>>);

define_class!(
    #[unsafe(super(NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ResponderState]
    struct SpellingResponder;

    impl SpellingResponder {
        #[unsafe(method(checkSpelling:))]
        fn find(&self, _sender: Option<&AnyObject>) {
            self.queue(PanelAction::Find);
        }

        #[unsafe(method(changeSpelling:))]
        fn change(&self, sender: Option<&AnyObject>) {
            if let Some(sender) = sender {
                // NSChangeSpelling supplies the edited replacement via selectedCell.stringValue.
                let cell = unsafe {
                    let responds: bool = msg_send![sender, respondsToSelector: sel!(selectedCell)];
                    if responds {
                        msg_send![sender, selectedCell]
                    } else {
                        None::<Retained<AnyObject>>
                    }
                };
                if let Some(value) = sender_text(cell.as_deref().unwrap_or(sender)) {
                    self.queue(PanelAction::Change(value));
                }
            }
        }

        #[unsafe(method(ignoreSpelling:))]
        fn ignore(&self, sender: Option<&AnyObject>) {
            let word = sender.and_then(sender_text).unwrap_or_default();
            self.queue(PanelAction::Ignore(word));
        }
    }
);

impl SpellingResponder {
    fn queue(&self, action: PanelAction) {
        if let Some(route) = self.ivars().0.borrow().as_ref() {
            ACTIONS.with_borrow_mut(|actions| {
                actions.push_back((route.tag, route.target, action));
                actions.truncate(32);
            });
            route.context.request_repaint_of(route.target.0);
        }
    }
}

fn sender_text(sender: &AnyObject) -> Option<String> {
    // AppKit can supply a control, cell, or string from the spelling panel.
    unsafe {
        let string: bool = msg_send![sender, isKindOfClass: class!(NSString)];
        if string {
            let sender = &*(sender as *const AnyObject as *const NSString);
            return Some(sender.to_string());
        }
        let responds: bool = msg_send![sender, respondsToSelector: sel!(stringValue)];
        if responds {
            let text: Option<Retained<NSString>> = msg_send![sender, stringValue];
            text.map(|text| text.to_string())
        } else {
            None
        }
    }
}

impl Service {
    fn tag(&mut self) -> isize {
        *self
            .tag
            .get_or_insert_with(NSSpellChecker::uniqueSpellDocumentTag)
    }

    pub(super) fn attach(&mut self, context: &egui::Context, id: Id) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        if !context.input(|input| input.viewport().focused.unwrap_or(input.focused)) {
            return;
        }
        static BRIDGE_KEY: u8 = 0;
        let key = ptr::from_ref(&BRIDGE_KEY).cast();
        // Keep the forwarding responder alive as long as its native window.
        // Window and responder-chain access are confined to the AppKit thread.
        unsafe {
            let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
            let Some(window): Option<Retained<NSWindow>> = msg_send![&*app, keyWindow] else {
                return;
            };
            let window_ptr = Retained::as_ptr(&window).cast::<AnyObject>();
            let associated = ffi::objc_getAssociatedObject(window_ptr, key);
            let bridge = if associated.is_null() {
                let bridge: Retained<SpellingResponder> = msg_send![
                    super(
                        mtm.alloc::<SpellingResponder>()
                            .set_ivars(ResponderState::default())
                    ),
                    init
                ];
                bridge.setNextResponder(window.nextResponder().as_deref());
                ffi::objc_setAssociatedObject(
                    window_ptr.cast_mut(),
                    key,
                    Retained::as_ptr(&bridge).cast::<AnyObject>().cast_mut(),
                    ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
                );
                window.setNextResponder(Some(&bridge));
                bridge
            } else {
                Retained::retain(associated.cast::<SpellingResponder>().cast_mut()).unwrap()
            };
            bridge.ivars().0.replace(Some(Route {
                context: context.clone(),
                target: (context.viewport_id(), id),
                tag: self.tag(),
            }));
        }
    }

    pub(super) fn take_action(&self, target: Target) -> Option<PanelAction> {
        let tag = self.tag?;
        ACTIONS.with_borrow_mut(|actions| {
            let index = actions
                .iter()
                .position(|(owner, key, _)| *owner == tag && *key == target)?;
            actions.remove(index).map(|(_, _, action)| action)
        })
    }

    pub(super) fn revision(&self) -> Revision {
        let checker = NSSpellChecker::sharedSpellChecker();
        let panel_tick = if self.panel_visible() {
            // The native panel's Learn button can update the dictionary directly.
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |now| (now.as_millis() / 500) as u64)
        } else {
            0
        };
        Revision {
            dictionary: DICTIONARY_CHANGE.get(),
            language: checker.language().to_string(),
            automatic: checker.automaticallyIdentifiesLanguages(),
            panel_tick,
        }
    }

    pub(super) fn check(&mut self, text: &str, spelling: bool, grammar: bool) -> Vec<Check> {
        if text.is_empty() {
            return Vec::new();
        }
        let checker = NSSpellChecker::sharedSpellChecker();
        let string = NSString::from_str(text);
        let offsets = utf16_offsets(text);
        let range = NSRange::new(0, offsets.len() - 1);
        let mut types = NSTextCheckingType::empty();
        if spelling {
            types |= NSTextCheckingType::Spelling;
        }
        if grammar {
            types |= NSTextCheckingType::Grammar;
        }
        // No options or out parameters. AppKit uses the spelling panel's language.
        let results = unsafe {
            checker.checkString_range_types_options_inSpellDocumentWithTag_orthography_wordCount(
                &string,
                range,
                types.bits(),
                None,
                self.tag(),
                None,
                ptr::null_mut(),
            )
        };
        results
            .iter()
            .filter_map(|result| {
                let kind = match result.resultType() {
                    NSTextCheckingType::Spelling => Kind::Spelling,
                    NSTextCheckingType::Grammar => Kind::Grammar,
                    _ => return None,
                };
                let range = byte_range(&offsets, result.range())?;
                (!range.is_empty()).then_some(Check { kind, range })
            })
            .collect()
    }

    pub(super) fn panel_visible(&self) -> bool {
        PANEL_OPENED.get()
            && MainThreadMarker::new().is_some_and(|mtm| {
                NSSpellChecker::sharedSpellChecker()
                    .spellingPanel(mtm)
                    .isVisible()
            })
    }

    pub(super) fn show_panel(&self) {
        if let Some(mtm) = MainThreadMarker::new() {
            NSSpellChecker::sharedSpellChecker()
                .spellingPanel(mtm)
                .orderFront(None);
            PANEL_OPENED.set(true);
        }
    }

    pub(super) fn show_word(&self, word: &str) {
        NSSpellChecker::sharedSpellChecker()
            .updateSpellingPanelWithMisspelledWord(&NSString::from_str(word));
    }

    pub(super) fn ignore(&mut self, word: &str) {
        NSSpellChecker::sharedSpellChecker()
            .ignoreWord_inSpellDocumentWithTag(&NSString::from_str(word), self.tag());
    }

    pub(super) fn learn(&self, word: &str) {
        NSSpellChecker::sharedSpellChecker().learnWord(&NSString::from_str(word));
        DICTIONARY_CHANGE.set(DICTIONARY_CHANGE.get().wrapping_add(1));
    }

    pub(super) fn unlearn(&self, word: &str) {
        NSSpellChecker::sharedSpellChecker().unlearnWord(&NSString::from_str(word));
        DICTIONARY_CHANGE.set(DICTIONARY_CHANGE.get().wrapping_add(1));
    }

    pub(super) fn learned(&self, word: &str) -> bool {
        NSSpellChecker::sharedSpellChecker().hasLearnedWord(&NSString::from_str(word))
    }

    pub(super) fn guesses(&mut self, text: &str, range: Range<usize>) -> Vec<String> {
        let checker = NSSpellChecker::sharedSpellChecker();
        let string = NSString::from_str(text);
        let range = native_range(text, range);
        let language = if checker.automaticallyIdentifiesLanguages() {
            checker.languageForWordRange_inString_orthography(range, &string, None)
        } else {
            Some(checker.language())
        };
        checker
            .guessesForWordRange_inString_language_inSpellDocumentWithTag(
                range,
                &string,
                language.as_deref(),
                self.tag(),
            )
            .map_or_else(Vec::new, |guesses| {
                guesses.iter().map(|guess| guess.to_string()).collect()
            })
    }

    pub(super) fn correction(&mut self, text: &str, range: Range<usize>) -> Option<String> {
        if !self
            .check(text, true, false)
            .iter()
            .any(|check| check.range == range)
        {
            return None;
        }
        let checker = NSSpellChecker::sharedSpellChecker();
        let string = NSString::from_str(text);
        let range = native_range(text, range);
        let language = if checker.automaticallyIdentifiesLanguages() {
            checker.languageForWordRange_inString_orthography(range, &string, None)
        } else {
            None
        }
        .unwrap_or_else(|| checker.language());
        checker
            .correctionForWordRange_inString_language_inSpellDocumentWithTag(
                range,
                &string,
                &language,
                self.tag(),
            )
            .map(|correction| correction.to_string())
    }
}

fn native_range(text: &str, range: Range<usize>) -> NSRange {
    NSRange::new(
        text[..range.start].encode_utf16().count(),
        text[range].encode_utf16().count(),
    )
}

fn utf16_offsets(text: &str) -> Vec<Option<usize>> {
    let mut offsets = Vec::with_capacity(text.len() + 1);
    for (index, ch) in text.char_indices() {
        offsets.push(Some(index));
        if ch.len_utf16() == 2 {
            offsets.push(None);
        }
    }
    offsets.push(Some(text.len()));
    offsets
}

fn byte_range(offsets: &[Option<usize>], range: NSRange) -> Option<Range<usize>> {
    let start = offsets.get(range.location).copied().flatten()?;
    let end = offsets
        .get(range.location.checked_add(range.length)?)
        .copied()
        .flatten()?;
    Some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires access to the macOS spelling service"]
    fn spell_check_a02_native_suggestions_and_unicode_ranges() {
        let text = "😀 A speling error.";
        let mut service = Service::default();
        let found = service.check(text, true, false);
        let misspelling = found
            .iter()
            .find(|check| &text[check.range.clone()] == "speling")
            .unwrap();
        assert_eq!(&text[misspelling.range.clone()], "speling");
        assert!(
            service
                .guesses(text, misspelling.range.clone())
                .iter()
                .any(|guess| guess == "spelling")
        );
        assert!(byte_range(&utf16_offsets(text), NSRange::new(1, 1)).is_none());
    }

    #[test]
    #[ignore = "requires access to the macOS spelling service"]
    fn spell_check_a03_native_ignore_uses_project_session_tag() {
        let word = "quizzlndorf";
        let first = "The quizzlndorf is here.";
        let another = "I saw the quizzlndorf again.";
        let has_word = |service: &mut Service, text: &str| {
            service
                .check(text, true, false)
                .iter()
                .any(|check| &text[check.range.clone()] == word)
        };
        let mut first_project = Service::default();
        let mut other_project = Service::default();
        assert!(has_word(&mut first_project, first));
        assert!(has_word(&mut other_project, first));
        first_project.ignore(word);
        assert!(!has_word(&mut first_project, first));
        assert!(!has_word(&mut first_project, another));
        assert!(has_word(&mut other_project, first));
        drop(first_project);
        let mut reopened = Service::default();
        assert!(has_word(&mut reopened, first));
    }

    #[test]
    #[ignore = "requires access to the macOS spelling service"]
    fn spell_check_a04_native_languages_and_mixed_input() {
        let checker = NSSpellChecker::sharedSpellChecker();
        let languages = checker.availableLanguages();
        assert!(
            languages
                .iter()
                .any(|language| language.to_string().starts_with("en"))
        );
        assert!(
            languages
                .iter()
                .any(|language| language.to_string().starts_with("fr"))
        );
        let passage = "This is an English sentence. Ceci est une phrase française. A quizzlndorf.";
        let mut service = Service::default();
        let checks = service.check(passage, true, false);
        eprintln!(
            "AppKit reported {:?}",
            checks
                .iter()
                .map(|check| &passage[check.range.clone()])
                .collect::<Vec<_>>()
        );
        assert!(
            checks
                .iter()
                .any(|check| &passage[check.range.clone()] == "quizzlndorf")
        );
    }
}
