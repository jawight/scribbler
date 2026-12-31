use eframe::egui;

#[derive(Clone, Copy)]
pub(crate) enum ToolbarIcon {
    Citation,
    Tags,
    Target,
    Export,
    Binder,
    Inspector,
    NewText,
    // Slot 7 is reserved for the former folder creation icon.
    Search = 8,
    Split,
    Pin,
    Lock,
    Settings,
    Trash,
    MoveUp,
    MoveDown,
    LinkHorizontal,
    CaseSensitive,
    TextInitial,
    Baseline,
    Highlighter,
    Palette,
    Plus,
    Bold,
    Italic,
    Underline,
    Strikethrough,
    PencilLine,
    Pencil,
    Captions,
    Pilcrow,
    // Slots 31 and 32 are reserved for the former plan history buttons.
    ListFilter = 33,
    Gear,
    List,
    Layers,
    Unlink,
    Merge,
    SquareArrowUpRightExit,
    Eye,
    Columns,
    MapPin,
    Menu,
    House,
    Check,
    FileText,
    Image,
    Folder,
    FolderOpen,
    ChartNoAxesGantt,
    Map,
    LineDotLeftHorizontal,
    LineDotTopVertical,
    Users,
    LandPlot,
    NotebookText,
    Box,
    MapPlus,
    ScrollText,
    BookSearch,
    Star,
    Diamond,
    Circle,
    Flag,
    User,
    Bookmark,
    ListIndentIncrease,
    ListIndentDecrease,
    GapVertical,
    BookmarkOff,
    SquarePen,
    Paintbrush,
    PencilSparkles,
    RotateCcw,
}

const ICON_POINTS: f32 = 16.0;
const ICON_COUNT: usize = ToolbarIcon::RotateCcw as usize + 1;
const SPRITE_COLUMNS: usize = 24;
const SPRITE_ROWS: usize = ICON_COUNT.div_ceil(SPRITE_COLUMNS);
const SPRITES: [&[u8]; 3] = [
    include_bytes!("../resources/icons/lucide/toolbar-16.png"),
    include_bytes!("../resources/icons/lucide/toolbar-32.png"),
    include_bytes!("../resources/icons/lucide/toolbar-48.png"),
];

impl ToolbarIcon {
    pub(crate) fn action(self, ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
        self.action_with_disabled_reason(ui, label, enabled, label)
    }

    pub(crate) fn action_with_disabled_reason(
        self,
        ui: &mut egui::Ui,
        label: &str,
        enabled: bool,
        reason: &str,
    ) -> egui::Response {
        let label = crate::tr(label);
        let response = ui.add_enabled(
            enabled,
            egui::Button::new("").min_size(egui::vec2(24.0, 24.0)),
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
        });
        self.paint(ui, &response);
        let reason = crate::tr(reason);
        if !response.enabled() && reason != label {
            describe(&response, reason);
        }
        response.on_hover_text(label).on_disabled_hover_text(reason)
    }

    pub(crate) fn toggle(
        self,
        ui: &mut egui::Ui,
        label: &str,
        enabled: bool,
        selected: bool,
        tooltip: &str,
    ) -> egui::Response {
        let response = ui.add_enabled(
            enabled,
            egui::Button::selectable(selected, "").min_size(egui::vec2(24.0, 0.0)),
        );
        response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::SelectableLabel,
                response.enabled(),
                selected,
                label,
            )
        });
        self.paint(ui, &response);
        if tooltip != label {
            let description = tooltip
                .strip_prefix(label)
                .and_then(|hint| hint.strip_prefix(" ("))
                .and_then(|hint| hint.strip_suffix(')'))
                .unwrap_or(tooltip);
            describe(&response, description);
        }
        response
            .on_hover_text(tooltip)
            .on_disabled_hover_text(tooltip)
    }

    pub(crate) fn checkbox(self, ui: &mut egui::Ui, selected: &mut bool, label: &str) {
        ui.horizontal(|ui| {
            ui.add(self.image(ui, ui.visuals().text_color()));
            ui.checkbox(selected, label);
        });
    }

    pub(crate) fn collapsible_header(
        self,
        ui: &mut egui::Ui,
        id: egui::Id,
        title: impl Into<egui::WidgetText>,
        default_open: bool,
        reveal: bool,
        body: impl FnOnce(&mut egui::Ui),
    ) -> egui::Response {
        use egui::collapsing_header::CollapsingState;

        let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, default_open);
        if !default_open {
            // The section starts closed even if egui restored a previous session's state.
            let first_frame = ui.data_mut(|data| {
                let initialized = data.get_temp_mut_or_default::<bool>(id.with("disclosure session"));
                !std::mem::replace(initialized, true)
            });
            if first_frame {
                state.set_open(false);
            }
        }
        if reveal {
            state.set_open(true);
        }
        let mut clicked = false;
        let mut header = state.show_header(ui, |ui| {
            let image = self.image(ui, ui.visuals().text_color());
            let response = ui.add(egui::Button::new((image, title.into())).frame(false));
            clicked = response.clicked();
            response
        });
        if clicked {
            header.toggle();
        }
        let (_, header, _) = header.body(body);
        header.inner
    }

    pub(crate) fn paint(self, ui: &egui::Ui, response: &egui::Response) {
        self.paint_at(
            ui,
            response.rect.center(),
            ui.style().interact(response).fg_stroke.color,
        );
    }

    pub(crate) fn paint_at(self, ui: &egui::Ui, center: egui::Pos2, tint: egui::Color32) {
        self.image(ui, tint).paint_at(
            ui,
            egui::Rect::from_center_size(center, egui::Vec2::splat(ICON_POINTS)),
        );
    }

    pub(crate) fn image(self, ui: &egui::Ui, tint: egui::Color32) -> egui::Image<'static> {
        let scale = ui.pixels_per_point().ceil().clamp(1.0, 3.0) as usize;
        let texture = sprite_texture(ui.ctx(), scale - 1);
        let slot = self as usize;
        let column = slot % SPRITE_COLUMNS;
        let row = slot / SPRITE_COLUMNS;
        let uv = egui::Rect::from_min_max(
            egui::pos2(
                column as f32 / SPRITE_COLUMNS as f32,
                row as f32 / SPRITE_ROWS as f32,
            ),
            egui::pos2(
                (column + 1) as f32 / SPRITE_COLUMNS as f32,
                (row + 1) as f32 / SPRITE_ROWS as f32,
            ),
        );
        egui::Image::new((texture.id(), egui::Vec2::splat(ICON_POINTS)))
            .uv(uv)
            .tint(tint)
    }
}

pub(crate) fn describe(response: &egui::Response, description: &str) {
    if !description.is_empty() {
        response.ctx.accesskit_node_builder(response.id, |node| {
            node.set_description(description);
        });
    }
}

fn sprite_texture(ctx: &egui::Context, index: usize) -> egui::TextureHandle {
    let key = egui::Id::new(("lucide toolbar sprite", index));
    if let Some(texture) = ctx.data(|data| data.get_temp(key)) {
        return texture;
    }
    let sprite = image::load_from_memory_with_format(SPRITES[index], image::ImageFormat::Png)
        .expect("valid bundled Lucide toolbar sprite")
        .into_rgba8();
    let size = [sprite.width() as usize, sprite.height() as usize];
    let texture = ctx.load_texture(
        format!("Lucide toolbar {}×", index + 1),
        egui::ColorImage::from_rgba_unmultiplied(size, sprite.as_raw()),
        egui::TextureOptions::LINEAR,
    );
    ctx.data_mut(|data| data.insert_temp(key, texture.clone()));
    texture
}

#[cfg(test)]
pub(crate) fn control_position(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
    let bounds = output
        .platform_output
        .accesskit_update
        .as_ref()?
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(label))?
        .1
        .bounds()?;
    Some(egui::pos2(
        ((bounds.x0 + bounds.x1) * 0.5) as f32,
        ((bounds.y0 + bounds.y1) * 0.5) as f32,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accessible_icon_descriptions_include_shortcuts_and_disabled_reasons() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ToolbarIcon::Captions.toggle(
                ui,
                "Inline Footnote",
                true,
                false,
                "Inline Footnote (Control–Option–F)",
            );
            ToolbarIcon::Trash.action_with_disabled_reason(
                ui,
                "Remove",
                false,
                "Move the scenes out of this plotline before removing it.",
            );
            ToolbarIcon::MoveUp.action(ui, "Move Up", true);
        });
        let update = output.platform_output.accesskit_update.unwrap();
        let node = |label| {
            &update
                .nodes
                .iter()
                .find(|(_, node)| node.label() == Some(label))
                .unwrap()
                .1
        };
        assert_eq!(
            node("Inline Footnote").description(),
            Some("Control–Option–F")
        );
        assert!(node("Remove").is_disabled());
        assert_eq!(
            node("Remove").description(),
            Some("Move the scenes out of this plotline before removing it.")
        );
        assert_eq!(node("Move Up").description(), None);
    }

    #[test]
    fn bundled_sprites_have_a_visible_icon_in_each_slot_and_are_cached() {
        let ctx = egui::Context::default();
        for (index, png) in SPRITES.iter().enumerate() {
            let tile = 16 * (index as u32 + 1);
            let sprite = image::load_from_memory_with_format(png, image::ImageFormat::Png)
                .unwrap()
                .into_rgba8();
            assert_eq!(
                sprite.dimensions(),
                (tile * SPRITE_COLUMNS as u32, tile * SPRITE_ROWS as u32)
            );
            for slot in 0..ICON_COUNT {
                let left = (slot % SPRITE_COLUMNS) as u32 * tile;
                let top = (slot / SPRITE_COLUMNS) as u32 * tile;
                assert!(
                    (0..tile).any(|y| {
                        (0..tile).any(|x| sprite.get_pixel(left + x, top + y).0[3] != 0)
                    })
                );
            }
            assert_eq!(
                sprite_texture(&ctx, index).id(),
                sprite_texture(&ctx, index).id()
            );
        }
    }
}
