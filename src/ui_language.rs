use std::cell::Cell;

use eframe::egui::{self, Ui};
use scribbler::preferences::{InterfaceLanguage, Preferences};

mod french;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Language {
    #[default]
    English,
    French,
}

thread_local! {
    // Menus and windows are created on the UI thread. A changed preference takes
    // effect when the next launch initializes that thread.
    static ACTIVE: Cell<Language> = const { Cell::new(Language::English) };
}

impl Language {
    fn from_preferred(preferred: impl IntoIterator<Item = impl AsRef<str>>) -> Self {
        preferred
            .into_iter()
            .find_map(|tag| {
                let base = tag.as_ref().split(['-', '_', '.']).next()?;
                if base.eq_ignore_ascii_case("en") {
                    Some(Self::English)
                } else if base.eq_ignore_ascii_case("fr") {
                    Some(Self::French)
                } else {
                    None
                }
            })
            .unwrap_or_default()
    }
}

#[cfg(target_os = "macos")]
fn system_language() -> Language {
    use objc2_foundation::NSLocale;
    Language::from_preferred(
        NSLocale::preferredLanguages()
            .iter()
            .map(|language| language.to_string()),
    )
}

#[cfg(not(target_os = "macos"))]
fn system_language() -> Language {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|variable| {
            std::env::var(variable)
                .ok()
                .filter(|value| !value.is_empty())
        })
        .unwrap_or_default();
    Language::from_preferred([locale])
}

pub(super) fn initialize(preferences: &Preferences) {
    let language = match preferences.interface_language {
        InterfaceLanguage::English => Language::English,
        InterfaceLanguage::French => Language::French,
        InterfaceLanguage::System => system_language(),
    };
    ACTIVE.set(language);
}

/// Translate app-owned display strings. User content and stored command names
/// must bypass the catalog.
pub(super) fn tr(label: &str) -> &str {
    match ACTIVE.get() {
        Language::English => label,
        Language::French => french::translate(label).unwrap_or(label),
    }
}

pub(super) fn pdf_page(page: usize, total: usize) -> String {
    match ACTIVE.get() {
        Language::English => format!("Page {page} of {total}"),
        Language::French => format!("Page {page} sur {total}"),
    }
}

pub(super) fn item_count(count: usize) -> String {
    match ACTIVE.get() {
        Language::English => format!("{count} items"),
        Language::French if count <= 1 => format!("{count} élément"),
        Language::French => format!("{count} éléments"),
    }
}

pub(super) fn previous_destination(path: &std::path::Path) -> String {
    let path = path.display();
    match ACTIVE.get() {
        Language::English => format!("Saved the copy. The previous destination remains at {path}."),
        Language::French => {
            format!(
                "Copie enregistrée. L’ancienne destination est conservée à l’emplacement {path}."
            )
        }
    }
}

pub(super) fn settings(ui: &mut Ui, selection: &mut InterfaceLanguage) -> bool {
    let label = |language| match language {
        InterfaceLanguage::System => tr("System Default"),
        InterfaceLanguage::English => "English",
        InterfaceLanguage::French => "Français",
    };
    let before = *selection;
    ui.horizontal(|ui| {
        ui.label(tr("Interface language"));
        egui::ComboBox::from_id_salt("interface-language")
            .selected_text(label(*selection))
            .show_ui(ui, |ui| {
                for language in [
                    InterfaceLanguage::System,
                    InterfaceLanguage::English,
                    InterfaceLanguage::French,
                ] {
                    ui.selectable_value(selection, language, label(language));
                }
            });
    });
    ui.label(tr("Restart Scribbler to apply the interface language."));
    before != *selection
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::project::ItemTimestamp;

    #[test]
    fn preference_language_resolves_regional_variants_and_falls_back() {
        assert!(Language::from_preferred(["fr-CA"]) == Language::French);
        assert!(Language::from_preferred(["de-DE", "en_GB", "fr"]) == Language::English);
        assert!(Language::from_preferred(["de-DE", "fr-FR"]) == Language::French);
        assert!(Language::from_preferred(["de-DE"]) == Language::English);
    }

    fn rendered_text(context: &egui::Context, workspace: &mut crate::Workspace) -> Vec<String> {
        let output = context.run_ui(Default::default(), |ui| workspace.startup_view(ui));
        let mut text = Vec::new();
        for shape in output.shapes {
            if let egui::epaint::Shape::Text(shape) = shape.shape {
                text.push(shape.galley.text().to_owned());
            }
        }
        text
    }

    #[test]
    fn french_find_commands_keep_shortcuts() {
        let mut workspace = crate::Workspace::blank();
        workspace.preferences.interface_language = InterfaceLanguage::French;
        initialize(&workspace.preferences);
        let ctx = egui::Context::default();
        let output = ctx.run_ui(Default::default(), |ui| {
            workspace.find.menu(ui);
            workspace.find.formatting.menu(ui);
        });
        let labels: Vec<_> = output.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        }).collect();
        for label in ["Rechercher le suivant", "⌘G", "Rechercher la mise en forme précédente", "⌃⌥⌘G"] {
            assert!(labels.contains(&label), "Missing {label}: {labels:?}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn french_editor_accessibility_names_preserve_manuscript() {
        let mut workspace = crate::Workspace::blank();
        workspace.preferences.interface_language = InterfaceLanguage::French;
        initialize(&workspace.preferences);
        let selected = workspace.selected.unwrap();
        workspace.project.get_mut(selected).unwrap().text = "Bold and Underline".into();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let output = ctx.run_ui(Default::default(), |ui| {
            workspace.editor(ui, false);
        });
        let tree = output.platform_output.accesskit_update.unwrap();
        let labels: Vec<_> = tree.nodes.iter().filter_map(|(_, node)| node.label()).collect();
        for label in ["Gras", "Souligné", "Mise en forme"] {
            assert!(labels.contains(&label), "Missing {label}: {labels:?}");
        }
        assert_eq!(workspace.project.get(selected).unwrap().text, "Bold and Underline");
    }

    #[test]
    fn french_snapshot_menu_and_inspector_preserve_stored_titles_and_status() {
        let mut workspace = crate::Workspace::blank();
        workspace.preferences.interface_language = InterfaceLanguage::French;
        initialize(&workspace.preferences);
        let selected = workspace.selected.unwrap();
        let item = workspace.project.get_mut(selected).unwrap();
        item.title = "Snapshot".into();
        item.text = "Example manuscript".into();
        item.status = Some("Draft".into());
        workspace.project.metadata.status_field_name = "Label".into();
        let context = egui::Context::default();
        let frame = context.run_ui(Default::default(), |ui| {
            workspace.document_toolbar_commands(ui);
            workspace.details(ui);
        });
        let labels: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        for label in [
            "Prendre un instantané",
            "Prendre un instantané nommé…",
            "Résumé",
            "Étiquette",
            "Snapshot",
            "Label",
            "Draft",
        ] {
            assert!(labels.contains(&label), "Missing {label}: {labels:?}");
        }
        let item = workspace.project.get(selected).unwrap();
        assert_eq!(item.title, "Snapshot");
        assert_eq!(item.status.as_deref(), Some("Draft"));
        assert_eq!(workspace.project.metadata.status_field_name, "Label");
        ACTIVE.set(Language::English);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn french_generic_research_preview_preserves_the_source_name() {
        use scribbler::project::{Attachment, Item, Kind};

        let mut preferences = Preferences::default();
        preferences.interface_language = InterfaceLanguage::French;
        initialize(&preferences);
        let mut item = Item::new("Research", Kind::Text);
        item.attachments.push(Attachment {
            name: "Research.example".into(),
            data_base64: "V2l0bmVzcw==".into(),
        });
        let mut viewer = crate::media_view::MediaViewer::default();
        let context = egui::Context::default();
        let frame = context.run_ui(Default::default(), |ui| {
            assert!(viewer.draw(ui, &item, false));
        });
        let labels: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        for label in [
            "Research.example",
            "Ce fichier de recherche ne dispose pas d’aperçu intégré.",
            "Ouvrir dans une autre application",
            "Coup d’œil",
        ] {
            assert!(labels.contains(&label), "Missing {label}: {labels:?}");
        }
        assert_eq!(item.attachments[0].name, "Research.example");
        ACTIVE.set(Language::English);
    }

    fn select_french(context: &egui::Context, workspace: &mut crate::Workspace) {
        let mut time = 0.0;
        let mut frame = |events| {
            time += 0.07;
            context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 900.0),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| workspace.preferences_dialog(ui.ctx()),
            )
        };
        let position = |output: &egui::FullOutput, label| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap()
        };
        let pointer = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(Vec::new());
        let english = position(&frame(Vec::new()), "English");
        frame(vec![
            egui::Event::PointerMoved(english),
            pointer(english, true),
        ]);
        frame(vec![pointer(english, false)]);
        let french = position(&frame(Vec::new()), "Français");
        frame(vec![
            egui::Event::PointerMoved(french),
            pointer(french, true),
        ]);
        frame(vec![pointer(french, false)]);
    }

    #[test]
    fn preferences_a05_relaunch_updates_visible_launcher_and_keeps_regional_date() {
        let timestamp = ItemTimestamp::UnixSeconds(1_700_000_000);
        let date = timestamp.to_string();
        let path = std::env::temp_dir().join(format!(
            "scribbler-ui-language-{}.json",
            uuid::Uuid::new_v4()
        ));
        let mut workspace = crate::Workspace::blank();
        workspace.preferences.interface_language = InterfaceLanguage::English;
        initialize(&workspace.preferences);
        let context = egui::Context::default();
        assert!(rendered_text(&context, &mut workspace).contains(&"New Project…".to_owned()));

        workspace.show_preferences = true;
        workspace.preferences_path = Some(path.clone());
        select_french(&context, &mut workspace);
        assert_eq!(
            workspace.preferences.interface_language,
            InterfaceLanguage::French
        );
        assert_eq!(tr("File"), "File");
        assert!(rendered_text(&context, &mut workspace).contains(&"New Project…".to_owned()));

        let persisted = Preferences::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        initialize(&persisted);
        let restarted_context = egui::Context::default();
        let mut restarted = crate::Workspace::blank();
        restarted.preferences = persisted;
        let actual = rendered_text(&restarted_context, &mut restarted);
        assert!(actual.contains(&"Nouveau projet…".to_owned()), "{actual:?}");
        assert!(
            actual.contains(&"Ouvrir un projet…".to_owned()),
            "{actual:?}"
        );
        assert_eq!(tr("File"), "Fichier");
        assert_eq!(
            tr("Save and Rebuild Search Indexes"),
            "Enregistrer et reconstruire les index de recherche"
        );
        assert_eq!(pdf_page(2, 5), "Page 2 sur 5");
        assert_eq!(item_count(1), "1 élément");
        assert_eq!(item_count(5), "5 éléments");
        assert!(
            previous_destination(std::path::Path::new("Saved manuscript.scbr"))
                .ends_with("Saved manuscript.scbr.")
        );
        assert_eq!(timestamp.to_string(), date);
        ACTIVE.set(Language::English);
    }
}
