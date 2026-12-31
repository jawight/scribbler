use crate::ui_language::tr;
use super::Workspace;
use eframe::egui;
use scribbler::preferences::{AppearanceTheme, Preferences, ThemeCategories};
use std::{io, path::Path};

const DEFAULT_THEME: &str = "Default";
const THEME_EXTENSION: &str = "scribbler-theme";

pub(super) enum ThemePrompt {
    Save {
        name: Option<String>,
        categories: ThemeCategories,
    },
    Replace(String, AppearanceTheme),
    Delete(String),
    Appearance(AppearanceTheme),
}

fn default_theme_name(name: &str) -> bool {
    name.eq_ignore_ascii_case(DEFAULT_THEME)
}

impl Workspace {
    pub(super) fn theme_management_menu(&mut self, ui: &mut egui::Ui) {
        let mut load = None;
        let mut import = false;
        ui.menu_button(tr("Manage Themes"), |ui| {
            ui.menu_button(tr("Load Theme"), |ui| {
                if ui.button(DEFAULT_THEME).clicked() {
                    load = Some(AppearanceTheme::capture(
                        &Preferences::default(),
                        ThemeCategories::default(),
                    ));
                    ui.close();
                }
                for (name, theme) in self
                    .preferences
                    .appearance_themes
                    .iter()
                    .filter(|(name, _)| !default_theme_name(name))
                {
                    if ui.button(name).clicked() {
                        load = Some(theme.clone());
                        ui.close();
                    }
                }
            });
            ui.add_enabled_ui(
                self.preferences
                    .appearance_themes
                    .keys()
                    .any(|name| !default_theme_name(name)),
                |ui| {
                    ui.menu_button(tr("Delete Theme"), |ui| {
                        for name in self.preferences.appearance_themes.keys() {
                            if !default_theme_name(name) && ui.button(name).clicked() {
                                self.theme_prompt = Some(ThemePrompt::Delete(name.clone()));
                                ui.close();
                            }
                        }
                    });
                },
            );
            ui.separator();
            for (label, name) in [
                ("Save Theme…", Some(String::new())),
                ("Save Theme to File…", None),
            ] {
                if ui.button(label).clicked() {
                    self.theme_prompt = Some(ThemePrompt::Save {
                        name,
                        categories: ThemeCategories::default(),
                    });
                    ui.close();
                }
            }
            if ui.button("Load Theme from File…").clicked() {
                import = true;
                ui.close();
            }
        });
        let result = if import && let Some(path) = theme_file_dialog().pick_file() {
            self.load_appearance_theme_file(&path, ui.ctx())
        } else if let Some(theme) = load {
            self.begin_theme_load(theme, ui.ctx())
        } else {
            Ok(())
        };
        if let Err(error) = result {
            self.report_theme_error(error);
        }
    }

    fn load_appearance_theme_file(&mut self, path: &Path, ctx: &egui::Context) -> io::Result<()> {
        self.begin_theme_load(AppearanceTheme::read(path)?, ctx)
    }

    fn begin_theme_load(&mut self, theme: AppearanceTheme, ctx: &egui::Context) -> io::Result<()> {
        if theme
            .dark_mode()
            .is_some_and(|dark| dark != self.preferences.dark_appearance)
        {
            self.theme_prompt = Some(ThemePrompt::Appearance(theme));
            Ok(())
        } else {
            self.apply_appearance_theme(&theme, true, ctx)
        }
    }

    pub(super) fn theme_management_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut prompt) = self.theme_prompt.take() else {
            return;
        };
        let modal = egui::Modal::new(egui::Id::new("manage appearance theme")).show(ctx, |ui| {
            let (accept, alternate, valid) = match &mut prompt {
                ThemePrompt::Save { name, categories } => {
                    ui.heading("Save Appearance Theme");
                    let valid_name = if let Some(name) = name {
                        ui.label(tr("Theme name"));
                        ui.text_edit_singleline(name);
                        let name = name.trim();
                        if default_theme_name(name) {
                            ui.label("Default is reserved for the built-in theme.");
                        }
                        !name.is_empty() && !default_theme_name(name)
                    } else {
                        true
                    };
                    ui.checkbox(&mut categories.mode, "Light or dark appearance");
                    ui.checkbox(&mut categories.editor_colors, "Editor colors");
                    ui.checkbox(&mut categories.page_background, "Page View background");
                    ui.checkbox(&mut categories.reference_colors, "Quick Reference colors");
                    ("Save", None, valid_name && !categories.is_empty())
                }
                ThemePrompt::Replace(name, _) => {
                    ui.heading("Replace Theme?");
                    ui.label(format!("Replace the saved appearance in “{name}”?"));
                    ("Replace", None, true)
                }
                ThemePrompt::Delete(name) => {
                    ui.heading("Delete Theme?");
                    ui.label(format!("Remove “{name}” from saved themes?"));
                    ("Delete", None, true)
                }
                ThemePrompt::Appearance(theme) => {
                    ui.heading("Change Appearance?");
                    let mode = if theme.dark_mode() == Some(true) {
                        "dark"
                    } else {
                        "light"
                    };
                    ui.label(format!("This theme was saved for {mode} appearance."));
                    ("Switch Mode", Some("Keep Current Mode"), true)
                }
            };
            ui.horizontal(|ui| {
                let canceled = ui.button(tr("Cancel")).clicked();
                let used_alternate = alternate.is_some_and(|label| ui.button(label).clicked());
                let accepted = ui.add_enabled(valid, egui::Button::new(accept)).clicked();
                (accepted, used_alternate, canceled)
            })
            .inner
        });
        let (accepted, used_alternate, canceled) = modal.inner;
        if !accepted && !used_alternate {
            if !canceled && !modal.should_close() {
                self.theme_prompt = Some(prompt);
            }
            return;
        }
        let result = match prompt {
            ThemePrompt::Save { name, categories } => {
                let theme = AppearanceTheme::capture(&self.preferences, categories);
                if let Some(name) = name {
                    let name = name.trim().to_owned();
                    if self.preferences.appearance_themes.contains_key(&name) {
                        self.theme_prompt = Some(ThemePrompt::Replace(name, theme));
                        return;
                    }
                    self.install_appearance_theme(name, theme, ctx)
                } else {
                    self.save_appearance_theme_file(&theme)
                }
            }
            ThemePrompt::Replace(name, theme) => self.install_appearance_theme(name, theme, ctx),
            ThemePrompt::Delete(name) => {
                let mut updated = self.preferences.clone();
                if default_theme_name(&name) || updated.appearance_themes.remove(&name).is_none() {
                    return;
                }
                self.commit_managed_preferences(updated, ctx)
            }
            ThemePrompt::Appearance(theme) => self.apply_appearance_theme(&theme, accepted, ctx),
        };
        if let Err(error) = result {
            self.report_theme_error(error);
        }
    }

    fn install_appearance_theme(
        &mut self,
        name: String,
        theme: AppearanceTheme,
        ctx: &egui::Context,
    ) -> io::Result<()> {
        let mut updated = self.preferences.clone();
        updated.appearance_themes.insert(name, theme);
        self.commit_managed_preferences(updated, ctx)
    }

    fn save_appearance_theme_file(&self, theme: &AppearanceTheme) -> io::Result<()> {
        let Some(path) = theme_file_dialog()
            .set_file_name(format!("Appearance.{THEME_EXTENSION}"))
            .save_file()
        else {
            return Ok(());
        };
        let path = if path.extension().is_none() {
            path.with_extension(THEME_EXTENSION)
        } else {
            path
        };
        self.export_appearance_theme(theme, &path)
    }

    fn export_appearance_theme(&self, theme: &AppearanceTheme, path: &Path) -> io::Result<()> {
        self.ensure_settings_export_destination(path)?;
        theme.write(path)
    }

    fn apply_appearance_theme(
        &mut self,
        theme: &AppearanceTheme,
        change_mode: bool,
        ctx: &egui::Context,
    ) -> io::Result<()> {
        let mut updated = self.preferences.clone();
        theme.apply(&mut updated, change_mode)?;
        self.commit_managed_preferences(updated, ctx)
    }

    fn report_theme_error(&mut self, error: io::Error) {
        self.problem = Some(format!("Could not complete the theme operation. {error}"));
    }
}

fn theme_file_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("Scribbler Theme", &[THEME_EXTENSION])
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::preferences::SettingsSnapshot;
    use std::{fs, path::PathBuf};

    struct Profile {
        path: PathBuf,
        workspace: Workspace,
        ctx: egui::Context,
        output: egui::FullOutput,
        time: f64,
    }

    impl Profile {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("scribbler-theme-{}", uuid::Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            let mut workspace = Workspace::blank();
            workspace.preferences_path = Some(path.join("preferences.json"));
            let ctx = egui::Context::default();
            ctx.global_style_mut(|style| style.animation_time = 0.0);
            workspace.apply_appearance(&ctx);
            Self {
                path,
                workspace,
                ctx,
                output: Default::default(),
                time: 0.0,
            }
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.1;
            self.output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 750.0),
                    )),
                    time: Some(self.time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    self.workspace.settings_management_controls(ui);
                    self.workspace.theme_management_dialog(ui.ctx());
                },
            );
        }

        fn position(&self, label: &str) -> Option<egui::Pos2> {
            self.output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        Some(text.visual_bounding_rect().center())
                    }
                    _ => None,
                })
        }

        fn click(&mut self, label: &str) {
            let pos = self
                .position(label)
                .unwrap_or_else(|| panic!("missing {label:?}"));
            for pressed in [true, false] {
                self.frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
            self.frame(Vec::new());
        }

        fn open_theme_submenu(&mut self, label: &str) {
            self.click("Manage Themes");
            let pos = self.position(label).expect("theme submenu");
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            self.frame(Vec::new());
        }

        fn install_test_theme(&mut self) {
            let theme =
                AppearanceTheme::capture(&self.workspace.preferences, ThemeCategories::default());
            self.workspace
                .install_appearance_theme("Test theme".into(), theme, &self.ctx)
                .unwrap();
        }

        fn reopened(&self) -> Preferences {
            Preferences::read(&self.path.join("preferences.json")).unwrap()
        }
    }

    impl Drop for Profile {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn preferences_a02_default_loads_and_does_not_appear_in_delete_menu() {
        let mut app = Profile::new();
        app.workspace.preferences.page_view.paper_color = Some([90, 80, 70]);
        app.install_test_theme();

        app.frame(Vec::new());
        app.open_theme_submenu("Load Theme");
        assert!(app.position(DEFAULT_THEME).is_some());
        app.click(DEFAULT_THEME);
        assert_eq!(app.workspace.preferences.page_view.paper_color, None);
        assert_eq!(app.reopened().page_view.paper_color, None);

        app.open_theme_submenu("Delete Theme");
        assert!(app.position("Test theme").is_some());
        assert!(app.position(DEFAULT_THEME).is_none());
    }

    #[test]
    fn preferences_a03_editor_colors_file_applies_without_installing_or_changing_corrections() {
        let mut app = Profile::new();
        let path = app.path.join("Colors.scribbler-theme");
        app.workspace.preferences.page_view.paper_color = Some([10, 20, 30]);
        let theme = AppearanceTheme::capture(
            &app.workspace.preferences,
            ThemeCategories {
                mode: false,
                editor_colors: true,
                page_background: false,
                reference_colors: false,
            },
        );
        app.workspace
            .export_appearance_theme(&theme, &path)
            .unwrap();

        app.workspace.preferences.page_view.paper_color = Some([200, 100, 50]);
        app.workspace.preferences.page_view.fixed_width_background = Some([30, 40, 50]);
        app.workspace.preferences.page_view.background = Some([60, 70, 80]);
        app.workspace.preferences.dark_appearance = true;
        app.workspace.preferences.correct_spelling_as_you_type = Some(true);
        app.workspace
            .load_appearance_theme_file(&path, &app.ctx)
            .unwrap();

        for preferences in [&app.workspace.preferences, &app.reopened()] {
            assert_eq!(preferences.page_view.paper_color, Some([10, 20, 30]));
            assert_eq!(preferences.page_view.fixed_width_background, None);
            assert_eq!(preferences.page_view.background, Some([60, 70, 80]));
            assert!(preferences.dark_appearance);
            assert_eq!(preferences.correct_spelling_as_you_type, Some(true));
            assert!(preferences.appearance_themes.is_empty());
        }
    }

    #[test]
    fn preferences_a04_cancel_theme_deletion_preserves_theme_and_active_appearance() {
        let mut app = Profile::new();
        app.workspace.preferences.dark_appearance = true;
        app.workspace.preferences.page_view.paper_color = Some([80, 80, 80]);
        app.install_test_theme();
        let before = fs::read(app.path.join("preferences.json")).unwrap();

        app.frame(Vec::new());
        app.open_theme_submenu("Delete Theme");
        app.click("Test theme");
        assert!(app.position("Delete Theme?").is_some());
        app.click("Cancel");
        assert!(app.workspace.theme_prompt.is_none());
        assert_eq!(fs::read(app.path.join("preferences.json")).unwrap(), before);
        assert!(
            app.workspace
                .preferences
                .appearance_themes
                .contains_key("Test theme")
        );
        assert!(app.workspace.preferences.dark_appearance);
        assert_eq!(
            app.workspace.preferences.page_view.paper_color,
            Some([80, 80, 80])
        );
    }

    #[test]
    fn preferences_theme_mismatch_prompts_and_invalid_files_leave_profile_unchanged() {
        let mut app = Profile::new();
        app.install_test_theme();
        let before = fs::read(app.path.join("preferences.json")).unwrap();
        let invalid = app.path.join("Invalid.scribbler-theme");
        fs::write(&invalid, br#"{"version":1,"reopen_last_project":false}"#).unwrap();
        assert!(
            app.workspace
                .load_appearance_theme_file(&invalid, &app.ctx)
                .is_err()
        );
        assert_eq!(fs::read(app.path.join("preferences.json")).unwrap(), before);

        let mut dark = Preferences::default();
        dark.dark_appearance = true;
        dark.page_view.paper_color = Some([8, 16, 24]);
        let theme = AppearanceTheme::capture(&dark, ThemeCategories::default());
        app.workspace
            .begin_theme_load(theme.clone(), &app.ctx)
            .unwrap();
        app.frame(Vec::new());
        app.frame(Vec::new());
        assert!(app.position("Change Appearance?").is_some());
        app.click("Keep Current Mode");
        assert!(!app.reopened().dark_appearance);
        assert_eq!(app.reopened().page_view.paper_color, Some([8, 16, 24]));

        app.workspace.begin_theme_load(theme, &app.ctx).unwrap();
        app.frame(Vec::new());
        app.frame(Vec::new());
        app.click("Switch Mode");
        assert!(app.reopened().dark_appearance);
        assert!(app.ctx.global_style().visuals.dark_mode);
        let settings = SettingsSnapshot::current(&app.workspace.preferences).unwrap();
        assert_eq!(
            settings
                .applied_to(&app.workspace.preferences)
                .unwrap()
                .appearance_themes
                .len(),
            1
        );
        assert!(
            settings
                .applied_to(&Preferences::default())
                .unwrap()
                .appearance_themes
                .is_empty()
        );
    }
}
