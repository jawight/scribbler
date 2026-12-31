use std::{
    borrow::Cow,
    collections::HashMap,
    ops::Range,
    sync::{Arc, Mutex},
};

use eframe::egui::{self, Id, ViewportId};
use scribbler::preferences::Preferences;

use crate::proofreading::{self, Category};

type Target = (ViewportId, Id);

#[derive(Clone)]
pub(super) struct Emphasis {
    category: Category,
    source: String,
    ranges: Vec<Range<usize>>,
}

impl Emphasis {
    pub(super) fn ranges(&self, text: &str) -> Cow<'_, [Range<usize>]> {
        if text == self.source {
            Cow::Borrowed(&self.ranges)
        } else {
            Cow::Owned(proofreading::ranges_after_edit(
                &self.source,
                text,
                &self.ranges,
            ))
        }
    }

    fn update(&mut self, text: &str) {
        self.ranges = self.ranges(text).into_owned();
        self.source.clear();
        self.source.push_str(text);
    }
}

#[derive(Default)]
struct Panel {
    open: bool,
    fade: u8,
    target: Option<Target>,
    focused_window: Option<(ViewportId, Option<Id>)>,
    current_text: HashMap<Target, String>,
    emphasis: HashMap<Target, Arc<Emphasis>>,
    error: Option<String>,
}

impl Panel {
    fn begin(&mut self, fade: u8) {
        self.fade = fade.min(90);
        self.current_text.clear();
        self.focused_window = None;
    }

    fn follow_focus(&mut self) {
        let target = match self.focused_window {
            Some((window, Some(focus))) => Some((window, focus)),
            Some((_, None)) => None,
            None => self.target,
        };
        let target = target.filter(|target| self.current_text.contains_key(target));
        if target != self.target {
            self.target = target;
            self.error = None;
        }
    }

    fn category(&self) -> Category {
        self.target
            .and_then(|target| self.emphasis.get(&target))
            .map_or(Category::None, |state| state.category)
    }

    fn refresh(&mut self, category: Category, spanish_dialogue: bool) {
        let Some(target) = self.target else { return };
        self.error = None;
        if category == Category::None {
            self.emphasis.remove(&target);
        } else if let Some(text) = self.current_text.get(&target) {
            match proofreading::analyze(text, category, spanish_dialogue) {
                Ok(ranges) => {
                    self.emphasis.insert(
                        target,
                        Arc::new(Emphasis {
                            category,
                            source: text.clone(),
                            ranges,
                        }),
                    );
                }
                Err(error) => self.error = Some(error.to_string()),
            }
        }
    }

    fn close(&mut self) {
        self.open = false;
        self.emphasis.clear();
        self.target = None;
        self.error = None;
    }
}

fn panel(ctx: &egui::Context) -> Arc<Mutex<Panel>> {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Arc<Mutex<Panel>>>(Id::new("linguistic focus state"))
            .clone()
    })
}

pub(super) fn begin_frame(ctx: &egui::Context, fade: u8) {
    panel(ctx).lock().unwrap().begin(fade);
}

const SHORTCUT_MODIFIERS: egui::Modifiers = egui::Modifiers {
    ctrl: true,
    mac_cmd: cfg!(target_os = "macos"),
    command: true,
    shift: false,
    alt: false,
};

pub(super) fn shortcut(ctx: &egui::Context) {
    let pressed = ctx.input_mut(|input| {
        let mut pressed = false;
        input.events.retain(|event| {
            if let egui::Event::Key {
                key: egui::Key::L,
                pressed: true,
                repeat,
                modifiers,
                ..
            } = event
                && modifiers.matches_exact(SHORTCUT_MODIFIERS)
            {
                pressed |= !repeat;
                return false;
            }
            true
        });
        pressed
    });
    if pressed {
        open(ctx);
    }
}

fn open(ctx: &egui::Context) {
    panel(ctx).lock().unwrap().open = true;
    ctx.request_repaint_of(ViewportId::ROOT);
}

pub(super) fn menu(ui: &mut egui::Ui) {
    if ui
        .add(egui::Button::new("Linguistic Focus…").shortcut_text("⌃⌘L"))
        .clicked()
    {
        open(ui.ctx());
        ui.close();
    }
}

pub(super) fn observe_window(ctx: &egui::Context) {
    if ctx.input(|input| input.viewport().focused.unwrap_or(input.focused)) {
        let focused = ctx.memory(|memory| memory.focused());
        panel(ctx).lock().unwrap().focused_window = Some((ctx.viewport_id(), focused));
    }
}

pub(super) fn observe_editor(ui: &egui::Ui, id: Id, text: &str) {
    let target = (ui.ctx().viewport_id(), id);
    let focused = ui.memory(|memory| memory.has_focus(id));
    let panel = panel(ui.ctx());
    let mut panel = panel.lock().unwrap();
    if let Some(emphasis) = panel.emphasis.get_mut(&target)
        && text != emphasis.source
    {
        Arc::make_mut(emphasis).update(text);
    }
    if panel.open && ui.is_enabled() && (focused || panel.target == Some(target)) {
        panel.current_text.insert(target, text.to_owned());
    }
}

pub(super) fn emphasis(ctx: &egui::Context, id: Id) -> Option<(Arc<Emphasis>, f32)> {
    let target = (ctx.viewport_id(), id);
    let panel = panel(ctx);
    let panel = panel.lock().unwrap();
    Some((
        panel.emphasis.get(&target)?.clone(),
        f32::from(panel.fade) / 100.0,
    ))
}

pub(super) fn show(ctx: &egui::Context, prefs: &mut Preferences) -> bool {
    let panel = panel(ctx);
    {
        let mut panel = panel.lock().unwrap();
        if !panel.open {
            return false;
        }
        panel.follow_focus();
    }

    let viewport = ViewportId::from_hash_of("linguistic focus panel");
    let builder = egui::ViewportBuilder::default()
        .with_title("Linguistic Focus")
        .with_inner_size([285.0, 335.0])
        .with_resizable(false)
        .with_window_level(egui::WindowLevel::AlwaysOnTop);
    let before = prefs.linguistic_focus_fade;
    ctx.show_viewport_immediate(viewport, builder, |ui, class| {
        let mut panel = panel.lock().unwrap();
        let mut close = ui.input(|input| input.viewport().close_requested())
            && class != egui::ViewportClass::EmbeddedWindow;
        let mut refresh = false;
        let mut category = panel.category();
        egui::CentralPanel::default().show_inside(ui, |ui| {
            if class == egui::ViewportClass::EmbeddedWindow {
                close |= ui.button("Close").clicked();
            }
            ui.add_enabled_ui(panel.target.is_some(), |ui| {
                for choice in Category::ALL {
                    ui.radio_value(&mut category, choice, choice.label());
                }
                if ui
                    .add(
                        egui::Slider::new(&mut panel.fade, 0..=90)
                            .text("Fade")
                            .suffix("%"),
                    )
                    .changed()
                {
                    prefs.linguistic_focus_fade = panel.fade;
                    refresh = true;
                }
                refresh |= ui.button("Refresh").clicked();
            });
            if panel.target.is_none() {
                ui.label("Focus a text editor to use Linguistic Focus.");
            }
            if let Some(error) = &panel.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
        });
        let repaint = if close {
            panel.close();
            if class != egui::ViewportClass::EmbeddedWindow {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
            true
        } else if refresh || category != panel.category() {
            panel.refresh(category, prefs.spanish_style_dialogue);
            true
        } else {
            false
        };
        if repaint {
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
    });
    prefs.linguistic_focus_fade != before
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    const SAMPLE: &str =
        "She quickly walked under the old bridge, and he said, “The kitten sleeps.”";

    fn focus(panel: &mut Panel, target: Target, text: &str) {
        panel.focused_window = Some((target.0, Some(target.1)));
        panel.current_text.insert(target, text.into());
        panel.follow_focus();
    }

    fn matches(panel: &Panel, target: Target) -> Vec<&str> {
        let state = &panel.emphasis[&target];
        state
            .ranges
            .iter()
            .map(|range| &state.source[range.clone()])
            .collect()
    }

    #[test]
    fn a01_shortcut_categories_and_clearing() {
        let ctx = egui::Context::default();
        let modifiers = SHORTCUT_MODIFIERS;
        let event = egui::Event::Key {
            key: egui::Key::L,
            physical_key: Some(egui::Key::L),
            pressed: true,
            repeat: false,
            modifiers,
        };
        let _ = ctx.run_ui(
            egui::RawInput {
                events: vec![event],
                ..Default::default()
            },
            |ui| {
                shortcut(ui.ctx());
            },
        );
        let state = panel(&ctx);
        let mut state = state.lock().unwrap();
        assert!(state.open);
        state.begin(65);
        let target = (ViewportId::ROOT, Id::new("text"));
        focus(&mut state, target, SAMPLE);
        let expected = [
            (Category::Nouns, "bridge"),
            (Category::Pronouns, "She"),
            (Category::Verbs, "walked"),
            (Category::Adjectives, "old"),
            (Category::Adverbs, "quickly"),
            (Category::Prepositions, "under"),
            (Category::Conjunctions, "and"),
        ];
        for (category, match_text) in expected {
            state.refresh(category, false);
            let found = matches(&state, target);
            assert!(found.contains(&match_text), "{category:?}: {found:?}");
            assert_eq!(state.category(), category);
            assert_eq!(state.emphasis.len(), 1);
        }
        state.refresh(Category::DirectSpeech, false);
        assert_eq!(state.category(), Category::DirectSpeech);
        state.refresh(Category::None, false);
        assert!(state.emphasis.is_empty());
        state.refresh(Category::Nouns, false);
        state.close();
        assert!(!state.open);
        assert!(state.emphasis.is_empty());
    }

    #[test]
    fn a02_edited_text_stays_visible_until_refresh_and_fade_round_trips() {
        let target = (ViewportId::ROOT, Id::new("text"));
        let mut panel = Panel::default();
        focus(&mut panel, target, "The cat sleeps.");
        panel.refresh(Category::Nouns, false);

        let inserted = "The cat sleeps. The dog quickly";
        let state = Arc::make_mut(panel.emphasis.get_mut(&target).unwrap());
        state.update(inserted);
        assert_eq!(matches(&panel, target), vec!["cat", " The dog quickly"]);
        let edited = "The cat sleeps. The dog quickly runs.";
        focus(&mut panel, target, edited);
        panel.refresh(panel.category(), false);
        assert_eq!(matches(&panel, target), vec!["cat", "dog"]);

        let after_paste = "The cat sleeps. The dog quickly runs. The bird is flying.";
        Arc::make_mut(panel.emphasis.get_mut(&target).unwrap()).update(after_paste);
        let after_delete = "The dog quickly runs. The bird is flying.";
        Arc::make_mut(panel.emphasis.get_mut(&target).unwrap()).update(after_delete);
        assert_eq!(matches(&panel, target), vec!["dog", " The bird is flying."]);

        panel.begin(82);
        focus(&mut panel, target, after_delete);
        panel.refresh(panel.category(), false);
        assert_eq!(matches(&panel, target), vec!["dog", "bird"]);
        let mut prefs = Preferences::default();
        prefs.linguistic_focus_fade = panel.fade;
        let serialized = serde_json::to_string(&prefs).unwrap();
        let restored: Preferences = serde_json::from_str(&serialized).unwrap();
        assert_eq!(restored.linguistic_focus_fade, 82);
    }

    #[test]
    fn a03_follows_editor_focus_across_views_and_clears_all() {
        let mut panel = Panel::default();
        let left = (ViewportId::ROOT, Id::new("left"));
        let right = (ViewportId::ROOT, Id::new("right"));
        let next_doc = (ViewportId::ROOT, Id::new("other document"));
        let project = (ViewportId::from_hash_of("second project"), Id::new("left"));
        let reference = (ViewportId::from_hash_of("quick reference"), Id::new("body"));

        for (target, category) in [
            (left, Category::Nouns),
            (right, Category::Verbs),
            (project, Category::Adverbs),
            (reference, Category::Pronouns),
        ] {
            focus(&mut panel, target, SAMPLE);
            assert_eq!(panel.category(), Category::None);
            panel.refresh(category, false);
            assert_eq!(panel.category(), category);
        }

        panel.begin(80);
        focus(&mut panel, left, SAMPLE);
        assert_eq!(panel.category(), Category::Nouns);
        focus(&mut panel, right, SAMPLE);
        assert_eq!(panel.category(), Category::Verbs);
        focus(&mut panel, next_doc, "A different document.");
        assert_eq!(panel.category(), Category::None);
        focus(&mut panel, project, SAMPLE);
        assert_eq!(panel.category(), Category::Adverbs);
        focus(&mut panel, reference, SAMPLE);
        panel.focused_window = None;
        panel.follow_focus();
        assert_eq!(panel.category(), Category::Pronouns);
        panel.focused_window = Some((ViewportId::ROOT, Some(Id::new("non-text control"))));
        panel.follow_focus();
        assert!(panel.target.is_none());
        panel.refresh(Category::Verbs, false);
        assert_eq!(panel.emphasis.len(), 4);
        panel.close();
        assert!(panel.emphasis.is_empty());
    }
}
