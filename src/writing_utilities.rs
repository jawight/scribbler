use eframe::egui::{self, Ui};
use scribbler::project::{DocumentIcon, Item, Kind, ResearchMediaKind};

use crate::{toolbar_icons::ToolbarIcon, ui_language::tr};
use uuid::Uuid;

const OUTLINER_GLYPHS: [(DocumentIcon, &str, &str); 4] = [
    (DocumentIcon::Star, "Star", "★"),
    (DocumentIcon::Diamond, "Diamond", "◆"),
    (DocumentIcon::Circle, "Circle", "●"),
    (DocumentIcon::Flag, "Flag", "⚑"),
];

const LUCIDE_ICONS: [(DocumentIcon, &str, ToolbarIcon); 20] = [
    (DocumentIcon::Bookmark, "Bookmark", ToolbarIcon::Bookmark),
    (
        DocumentIcon::LineDotTopVertical,
        "Chapter",
        ToolbarIcon::LineDotTopVertical,
    ),
    (DocumentIcon::Circle, "Circle", ToolbarIcon::Circle),
    (DocumentIcon::Diamond, "Diamond", ToolbarIcon::Diamond),
    (DocumentIcon::FileText, "Document", ToolbarIcon::FileText),
    (DocumentIcon::Flag, "Flag", ToolbarIcon::Flag),
    (DocumentIcon::Folder, "Folder", ToolbarIcon::Folder),
    (DocumentIcon::Image, "Image", ToolbarIcon::Image),
    (DocumentIcon::Box, "Item", ToolbarIcon::Box),
    (DocumentIcon::LandPlot, "Location", ToolbarIcon::LandPlot),
    (DocumentIcon::Map, "Map", ToolbarIcon::Map),
    (DocumentIcon::MapPin, "Map Pin", ToolbarIcon::MapPin),
    (
        DocumentIcon::NotebookText,
        "Notebook",
        ToolbarIcon::NotebookText,
    ),
    (DocumentIcon::Users, "People", ToolbarIcon::Users),
    (DocumentIcon::User, "Person", ToolbarIcon::User),
    (
        DocumentIcon::LineDotLeftHorizontal,
        "Plotline",
        ToolbarIcon::LineDotLeftHorizontal,
    ),
    (
        DocumentIcon::BookSearch,
        "Research",
        ToolbarIcon::BookSearch,
    ),
    (DocumentIcon::ScrollText, "Scroll", ToolbarIcon::ScrollText),
    (DocumentIcon::Star, "Star", ToolbarIcon::Star),
    (
        DocumentIcon::ChartNoAxesGantt,
        "Timeline",
        ToolbarIcon::ChartNoAxesGantt,
    ),
];

pub(super) fn icon(item: &Item) -> &'static str {
    item.icon
        .and_then(|chosen| {
            OUTLINER_GLYPHS
                .iter()
                .find(|(value, _, _)| *value == chosen)
        })
        .map_or_else(
            || match item.kind {
                Kind::Draft => "▤",
                Kind::Research | Kind::Folder => "□",
                Kind::Timeline => "☷",
                Kind::Trash => "×",
                Kind::Text => "–",
            },
            |(_, _, glyph)| glyph,
        )
}

pub(super) fn binder_icon_picker(
    ui: &mut Ui,
    item: &Item,
    open: bool,
    dimmed: bool,
) -> Option<Option<DocumentIcon>> {
    pick_icon(ui, item.icon, default_binder_icon(item, open), open, dimmed)
}

pub(super) fn pick_icon(
    ui: &mut Ui,
    current: Option<DocumentIcon>,
    default: ToolbarIcon,
    open: bool,
    dimmed: bool,
) -> Option<Option<DocumentIcon>> {
    let tint = if dimmed {
        ui.visuals().weak_text_color()
    } else {
        ui.visuals().text_color()
    };
    let icon = match current {
        Some(DocumentIcon::Folder | DocumentIcon::FolderOpen) if open => ToolbarIcon::FolderOpen,
        Some(DocumentIcon::FolderOpen) => ToolbarIcon::Folder,
        Some(DocumentIcon::Trash) => ToolbarIcon::Trash,
        Some(DocumentIcon::MapPlus) => ToolbarIcon::MapPlus,
        _ => LUCIDE_ICONS
            .iter()
            .find(|(icon, _, _)| Some(*icon) == current)
            .map_or(default, |(_, _, icon)| *icon),
    };
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(16.0), egui::Sense::click());
    let label = tr("Item Icon");
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
    });
    icon.paint_at(ui, rect.center(), tint);
    let keyboard_click = response.clicked() && !response.clicked_by(egui::PointerButton::Primary);
    let open =
        (response.double_clicked() || keyboard_click).then_some(egui::SetOpenCommand::Bool(true));
    egui::Popup::menu(&response.on_hover_text(tr("Double-click to change icon")))
        .open_memory(open)
        .show(|ui| icon_choices(ui, current))
        .and_then(|result| result.inner)
}

fn default_binder_icon(item: &Item, open: bool) -> ToolbarIcon {
    match item.kind {
        Kind::Folder
            if item.title.eq_ignore_ascii_case("Characters")
                || item.title.eq_ignore_ascii_case(tr("Characters")) =>
        {
            ToolbarIcon::Users
        }
        Kind::Folder
            if item.title.eq_ignore_ascii_case("Places")
                || item.title.eq_ignore_ascii_case(tr("Places")) =>
        {
            ToolbarIcon::LandPlot
        }
        Kind::Draft => ToolbarIcon::ScrollText,
        Kind::Research => ToolbarIcon::BookSearch,
        Kind::Folder if open => ToolbarIcon::FolderOpen,
        Kind::Folder => ToolbarIcon::Folder,
        Kind::Timeline => ToolbarIcon::ChartNoAxesGantt,
        Kind::Trash => ToolbarIcon::Trash,
        Kind::Text
            if item.replaceable_media_kind() == Some(ResearchMediaKind::Image)
                || item
                    .linked_media()
                    .and_then(|path| path.extension()?.to_str())
                    .is_some_and(|extension| {
                        ResearchMediaKind::Image
                            .extensions()
                            .iter()
                            .any(|supported| supported.eq_ignore_ascii_case(extension))
                    }) =>
        {
            ToolbarIcon::Image
        }
        Kind::Text => ToolbarIcon::FileText,
    }
}

pub(super) fn icon_menu(
    ui: &mut Ui,
    current: Option<DocumentIcon>,
) -> Option<Option<DocumentIcon>> {
    ui.menu_button(tr("Item Icon"), |ui| icon_choices(ui, current))
        .inner
        .flatten()
}

fn icon_choices(ui: &mut Ui, current: Option<DocumentIcon>) -> Option<Option<DocumentIcon>> {
    let height = (ui.ctx().content_rect().height() - 30.0).clamp(72.0, 420.0);
    egui::ScrollArea::vertical()
        .min_scrolled_height(height)
        .max_height(height)
        .auto_shrink([true, false])
        .show(ui, |ui| icon_choices_list(ui, current))
        .inner
}

fn icon_choices_list(ui: &mut Ui, current: Option<DocumentIcon>) -> Option<Option<DocumentIcon>> {
    if ui
        .selectable_label(current.is_none(), tr("Default"))
        .clicked()
    {
        ui.close();
        return Some(None);
    }
    let mut icons = LUCIDE_ICONS.map(|(value, label, icon)| (value, tr(label), icon));
    icons.sort_by_cached_key(|(_, label, _)| label.to_lowercase());
    for (value, label, icon) in icons {
        let image = icon.image(ui, ui.visuals().text_color());
        if ui
            .add(egui::Button::selectable(
                current == Some(value),
                (image, label),
            ))
            .clicked()
        {
            ui.close();
            return Some(Some(value));
        }
    }
    None
}

#[derive(Default)]
pub(super) struct Utilities {
    pub names_open: bool,
    naming_style: usize,
    names: Vec<String>,
}

impl Utilities {
    pub(super) fn draw(&mut self, ctx: &egui::Context) {
        if self.names_open {
            let mut open = true;
            egui::Window::new("Name Generator")
                .open(&mut open)
                .show(ctx, |ui| {
                    egui::ComboBox::from_label("Style")
                        .selected_text(NAME_STYLES[self.naming_style].0)
                        .show_ui(ui, |ui| {
                            for (index, (label, _, _)) in NAME_STYLES.iter().enumerate() {
                                if ui
                                    .selectable_label(self.naming_style == index, *label)
                                    .clicked()
                                {
                                    self.naming_style = index;
                                    self.names.clear();
                                }
                            }
                        });
                    if ui.button("Generate Names").clicked() {
                        let (_, first, last) = NAME_STYLES[self.naming_style];
                        self.names = generate_names(first, last, Uuid::new_v4().as_u128() as usize);
                    }
                    for name in &self.names {
                        ui.horizontal(|ui| {
                            ui.label(name);
                            if ui.button("Copy").clicked() {
                                ui.ctx().copy_text(name.clone());
                            }
                        });
                    }
                });
            self.names_open = open;
        }
    }
}

const NAME_STYLES: [(&str, &[&str], &[&str]); 2] = [
    (
        "Contemporary",
        &[
            "Maya", "Ellis", "Leona", "Nico", "Remy", "Talia", "Jules", "Ira",
        ],
        &[
            "Ames", "Navarro", "Sato", "Reed", "Bennett", "Ortiz", "Park", "Mehta",
        ],
    ),
    (
        "Fantasy",
        &[
            "Aven", "Ilyra", "Roven", "Essel", "Kael", "Neris", "Sova", "Orra",
        ],
        &[
            "Morrowmere",
            "Starbrook",
            "Thornwake",
            "Rimefall",
            "Valehart",
            "Stonebriar",
            "Ashfold",
            "Windrow",
        ],
    ),
];

fn generate_names(first: &[&str], last: &[&str], seed: usize) -> Vec<String> {
    let combinations = first.len() * last.len();
    (0..6)
        .map(|offset| {
            let index = (seed % combinations + 9 * offset) % combinations;
            format!("{} {}", first[index / last.len()], last[index % last.len()])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_picker_height_ignores_space_left_at_its_anchor() {
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                for available in [65.0, 500.0] {
                    let bounds =
                        egui::Rect::from_min_size(ui.min_rect().min, egui::vec2(200.0, available));
                    let menu = ui.scope_builder(egui::UiBuilder::new().max_rect(bounds), |ui| {
                        icon_choices(ui, None);
                    });
                    assert_eq!(menu.response.rect.height(), 420.0);
                }
            },
        );
    }

    #[test]
    fn writing_utilities_a02_restores_default_display_after_clearing_icon() {
        let mut item = Item::new("Scene", Kind::Text);
        let default = icon(&item);
        item.icon = Some(DocumentIcon::Star);
        let json = serde_json::to_vec(&item).unwrap();
        let mut item: Item = serde_json::from_slice(&json).unwrap();
        assert_ne!(icon(&item), default);
        item.icon = None;
        assert_eq!(icon(&item), default);
    }
}
