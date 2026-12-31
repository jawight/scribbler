use eframe::egui::{self, Color32, Id, Pos2, Rect, Vec2, pos2};

use super::{Magnification, MediaZoom};

pub(super) struct ImageTools {
    clockwise_turns: u8,
    flip_horizontal: bool,
    flip_vertical: bool,
    palette: bool,
    palette_origin: Option<Pos2>,
    fresh_scroll: bool,
}

impl Default for ImageTools {
    fn default() -> Self {
        Self {
            clockwise_turns: 0,
            flip_horizontal: false,
            flip_vertical: false,
            palette: false,
            palette_origin: None,
            fresh_scroll: true,
        }
    }
}

impl ImageTools {
    pub(super) fn reset_scroll_on_first_draw(&mut self, ui: &egui::Ui, salt: impl std::hash::Hash) {
        if std::mem::take(&mut self.fresh_scroll) {
            let id = ui.make_persistent_id(Id::new(salt));
            egui::scroll_area::State::default().store(ui.ctx(), id);
        }
    }

    pub(super) fn natural_size(&self, size: Vec2) -> Vec2 {
        if self.clockwise_turns.is_multiple_of(2) {
            size
        } else {
            size.yx()
        }
    }

    fn rotate(&mut self, anticlockwise: bool) {
        self.clockwise_turns = (self.clockwise_turns + if anticlockwise { 3 } else { 1 }) % 4;
    }

    fn source_uv(&self, mut displayed: Pos2) -> Pos2 {
        // The flip controls are relative to the displayed horizontal and vertical axes.
        if self.flip_horizontal {
            displayed.x = 1.0 - displayed.x;
        }
        if self.flip_vertical {
            displayed.y = 1.0 - displayed.y;
        }
        match self.clockwise_turns {
            1 => pos2(displayed.y, 1.0 - displayed.x),
            2 => pos2(1.0 - displayed.x, 1.0 - displayed.y),
            3 => pos2(1.0 - displayed.y, displayed.x),
            _ => displayed,
        }
    }

    pub(super) fn paint(&self, ui: &egui::Ui, rect: Rect, texture: egui::TextureId) {
        use egui::epaint::{Mesh, Vertex};

        let mut mesh = Mesh::with_texture(texture);
        mesh.vertices = [
            (rect.left_top(), pos2(0.0, 0.0)),
            (rect.right_top(), pos2(1.0, 0.0)),
            (rect.right_bottom(), pos2(1.0, 1.0)),
            (rect.left_bottom(), pos2(0.0, 1.0)),
        ]
        .into_iter()
        .map(|(pos, uv)| Vertex {
            pos,
            uv: self.source_uv(uv),
            color: Color32::WHITE,
        })
        .collect();
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        ui.painter().add(egui::Shape::mesh(mesh));
    }

    pub(super) fn open_palette(&mut self, response: &egui::Response) {
        if response.double_clicked() {
            self.palette = true;
            self.palette_origin = response.interact_pointer_pos();
            response.ctx.request_repaint();
        }
    }

    pub(super) fn palette(
        &mut self,
        ui: &egui::Ui,
        zoom_id: Id,
        magnification: &mut Magnification,
    ) -> Option<MediaZoom> {
        if !self.palette {
            return None;
        }
        let mut open = self.palette;
        let mut fit = None;
        let mut window = egui::Window::new("Image Tools")
            .id(zoom_id.with("image tools"))
            .open(&mut open)
            .enabled(ui.is_enabled())
            .resizable(false)
            .collapsible(false);
        if let Some(origin) = self.palette_origin.take() {
            window = window.default_pos(origin);
        }
        window.show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.flip_horizontal, "Flip Horizontally");
                ui.checkbox(&mut self.flip_vertical, "Flip Vertically");
            });
            let anticlockwise = ui.input(|input| input.modifiers.alt);
            let rotation = if anticlockwise {
                "Rotate Left"
            } else {
                "Rotate Right"
            };
            if ui
                .button(rotation)
                .on_hover_text("Hold Option to reverse rotation")
                .clicked()
            {
                self.rotate(anticlockwise);
            }
            ui.horizontal(|ui| {
                let mut percent = magnification.displayed * 100.0;
                if ui
                    .add_enabled(
                        !magnification.persistent,
                        egui::Slider::new(&mut percent, 1.0..=1600.0)
                            .logarithmic(true)
                            .suffix("%"),
                    )
                    .changed()
                {
                    magnification.mode = MediaZoom::Manual(percent / 100.0);
                }
                if ui
                    .add_enabled(!magnification.persistent, egui::Button::new("Actual Size"))
                    .clicked()
                {
                    magnification.mode = MediaZoom::Manual(1.0);
                }
            });
            ui.horizontal(|ui| fit = magnification.image_fit_controls(ui));
        });
        self.palette = open;
        fit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rit_02_flips_are_independent_screen_axes_and_rotation_is_reversible() {
        let mut tools = ImageTools::default();
        let corners = [
            pos2(0.0, 0.0),
            pos2(1.0, 0.0),
            pos2(1.0, 1.0),
            pos2(0.0, 1.0),
        ];
        let mapping = |tools: &ImageTools| {
            corners.map(|corner| {
                corners
                    .iter()
                    .position(|&source| source == tools.source_uv(corner))
                    .unwrap()
            })
        };

        assert_eq!(mapping(&tools), [0, 1, 2, 3]);
        tools.flip_horizontal = true;
        assert_eq!(mapping(&tools), [1, 0, 3, 2]);
        tools.flip_horizontal = false;
        tools.flip_vertical = true;
        assert_eq!(mapping(&tools), [3, 2, 1, 0]);
        tools.flip_horizontal = true;
        assert_eq!(mapping(&tools), [2, 3, 0, 1]);

        tools.rotate(false);
        assert_eq!(mapping(&tools), [1, 2, 3, 0]);
        assert_eq!(
            tools.natural_size(egui::vec2(800.0, 500.0)),
            egui::vec2(500.0, 800.0)
        );
        tools.rotate(true);
        assert_eq!(mapping(&tools), [2, 3, 0, 1]);
        assert!(tools.flip_horizontal && tools.flip_vertical);
    }
}

#[cfg(test)]
mod rendering_tests {
    use std::io::Cursor;

    use eframe::egui::{Event, Modifiers, PointerButton, RawInput, Shape, vec2};

    use super::*;
    use crate::media_view::{Media, MediaKind};

    struct Fixture {
        ctx: egui::Context,
        media: Media,
        magnification: Magnification,
        time: f64,
    }

    impl Fixture {
        fn new() -> Self {
            let ctx = egui::Context::default();
            let mut bytes = Cursor::new(Vec::new());
            let mut pixels =
                image::RgbaImage::from_pixel(720, 480, image::Rgba([230, 230, 230, 255]));
            for (x, y, color) in [
                (0, 0, [255, 0, 0, 255]),
                (719, 0, [0, 255, 0, 255]),
                (719, 479, [0, 0, 255, 255]),
                (0, 479, [255, 255, 0, 255]),
            ] {
                pixels.put_pixel(x, y, image::Rgba(color));
            }
            pixels
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            let media =
                Media::load(&ctx, "Corners.png", MediaKind::Image, bytes.into_inner()).unwrap();
            let mut magnification = Magnification::new(MediaKind::Image);
            magnification.mode = MediaZoom::Manual(1.0);
            Self {
                ctx,
                media,
                magnification,
                time: 0.0,
            }
        }

        fn frame(
            &mut self,
            events: Vec<Event>,
            size: Vec2,
        ) -> (egui::FullOutput, egui::scroll_area::ScrollAreaOutput<Vec2>) {
            self.time += 0.016;
            let mut rendered = None;
            let modifiers = events
                .iter()
                .find_map(|event| match event {
                    Event::PointerButton { modifiers, .. } => Some(*modifiers),
                    _ => None,
                })
                .unwrap_or_default();
            let output = self.ctx.run_ui(
                RawInput {
                    modifiers,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                    time: Some(self.time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    rendered = self.media.draw(
                        ui,
                        false,
                        false,
                        Id::new("test research image"),
                        &mut self.magnification,
                        None,
                    );
                },
            );
            (output, rendered.unwrap())
        }

        fn tools(&mut self) -> &mut ImageTools {
            let Media::Image { tools, .. } = &mut self.media else {
                panic!("expected loaded image")
            };
            tools
        }
    }

    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn rit_01_drag_pans_both_axes_and_a_fitted_image_cannot_pan() {
        let mut fixture = Fixture::new();
        let frame = vec2(420.0, 260.0);
        let initial = fixture.frame(vec![], frame).1;
        fixture.frame(vec![], frame);
        let start = initial.inner_rect.center();
        fixture.frame(vec![Event::PointerMoved(start), button(start, true)], frame);
        let moved = start - vec2(65.0, 42.0);
        let panned = fixture
            .frame(vec![Event::PointerMoved(moved)], frame)
            .1
            .state
            .offset;
        assert!(panned.x > 0.0 && panned.y > 0.0, "{panned:?}");
        let returned = fixture
            .frame(vec![Event::PointerMoved(start)], frame)
            .1
            .state
            .offset;
        assert!(
            returned.x < panned.x && returned.y < panned.y,
            "{returned:?}"
        );
        fixture.frame(vec![button(start, false)], frame);

        fixture.magnification.persistent = true;
        fixture.magnification.mode = MediaZoom::Page;
        fixture.frame(vec![], frame);
        fixture.frame(vec![Event::PointerMoved(start), button(start, true)], frame);
        let fitted = fixture
            .frame(vec![Event::PointerMoved(moved)], frame)
            .1
            .state
            .offset;
        assert_eq!(fitted, Vec2::ZERO);
    }

    #[test]
    fn rit_02_double_click_shows_the_palette_for_the_current_preview() {
        fn label_position(shape: &Shape, label: &str) -> Option<Pos2> {
            match shape {
                Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect().center())
                }
                Shape::Vec(shapes) => shapes.iter().find_map(|shape| label_position(shape, label)),
                _ => None,
            }
        }

        let mut fixture = Fixture::new();
        let size = vec2(760.0, 600.0);
        let initial = fixture.frame(vec![], size).1;
        let image = initial.inner_rect.min + vec2(65.0, 50.0);
        for _ in 0..2 {
            fixture.frame(vec![Event::PointerMoved(image), button(image, true)], size);
            fixture.frame(vec![button(image, false)], size);
        }
        assert!(fixture.tools().palette);
        fixture.frame(vec![], size);
        let position = |output: &egui::FullOutput, label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| label_position(&shape.shape, label))
                .unwrap_or_else(|| panic!("Missing palette control {label}"))
        };
        let output = fixture.frame(vec![], size).0;
        for label in [
            "Image Tools",
            "Flip Horizontally",
            "Flip Vertically",
            "Rotate Right",
            "Actual Size",
            "Scale to Fit",
            "Fit",
        ] {
            position(&output, label);
        }
        let rotate = position(&output, "Rotate Right");
        fixture.frame(
            vec![Event::PointerMoved(rotate), button(rotate, true)],
            size,
        );
        fixture.frame(vec![button(rotate, false)], size);
        assert_eq!(fixture.tools().clockwise_turns, 1);

        let option = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::ALT,
        };
        let changed_label = fixture.frame(vec![option(rotate, true)], size).0;
        position(&changed_label, "Rotate Left");
        fixture.frame(vec![option(rotate, false)], size);
        assert_eq!(fixture.tools().clockwise_turns, 0);
    }

    #[test]
    fn rit_03_fit_reacts_to_resize_and_rotation_while_one_time_fit_is_manual() {
        let mut fixture = Fixture::new();
        let large = vec2(600.0, 500.0);
        let small = vec2(450.0, 360.0);
        fixture.magnification.persistent = true;
        fixture.magnification.mode = MediaZoom::Page;
        let before = fixture.frame(vec![], large).1.inner;
        let resized = fixture.frame(vec![], small).1.inner;
        assert!(resized.x < before.x && resized.y < before.y);
        fixture.tools().rotate(false);
        let rotated = fixture.frame(vec![], small).1.inner;
        assert!(rotated.y > rotated.x);

        let mut once = Magnification::new(MediaKind::Image);
        let natural = fixture.tools().natural_size(vec2(720.0, 480.0));
        let fit = once.layout(Some(MediaZoom::Page), small, natural);
        assert_eq!(once.layout(None, large, natural), fit);
        assert!(!once.persistent);
        once.mode = MediaZoom::Manual(1.0);
        assert_eq!(once.layout(None, large, natural), vec2(480.0, 720.0));
    }

    #[test]
    fn rit_04_transforms_are_split_local_and_do_not_change_saved_or_exported_bytes()
    -> std::io::Result<()> {
        use crate::media_view::MediaViewer;
        use base64::Engine;
        use scribbler::{
            print::ResearchPrintJob,
            project::{Attachment, Item, Kind, Project},
        };

        let fixture = Fixture::new();
        let Media::Image { bytes, .. } = fixture.media else {
            panic!("expected test image")
        };
        let mut project = Project::new("Images");
        let mut item = Item::new("Picture", Kind::Text);
        let id = item.id;
        item.attachments.push(Attachment {
            name: "Corners.png".into(),
            data_base64: base64::engine::general_purpose::STANDARD.encode(&bytes),
        });
        project.items[1].children.push(item);
        let item = project.get(id).unwrap();
        let ctx = egui::Context::default();
        let mut viewer = MediaViewer::default();
        let split = |viewer: &mut MediaViewer, primary: &Item, secondary: &Item| {
            let _ = ctx.run_ui(Default::default(), |ui| {
                ui.columns(2, |panes| {
                    for (index, item) in [primary, secondary].into_iter().enumerate() {
                        let pane = &mut panes[index];
                        let zoom_id = pane.make_persistent_id(("research pane", index));
                        assert!(viewer.draw_in(pane, item, index == 1, zoom_id));
                    }
                });
            });
        };
        split(&mut viewer, item, item);
        let state = |viewer: &mut MediaViewer, pane: usize| {
            let Media::Image { tools, .. } =
                viewer.panes[pane].as_mut().unwrap().media.as_mut().unwrap()
            else {
                panic!("expected loaded image")
            };
            tools.clockwise_turns
        };
        let Media::Image { tools, .. } = viewer.panes[0].as_mut().unwrap().media.as_mut().unwrap()
        else {
            panic!("expected loaded image")
        };
        tools.rotate(false);
        assert_eq!(state(&mut viewer, 0), 1);
        assert_eq!(state(&mut viewer, 1), 0);
        assert!(
            matches!(viewer.print_job(item, false), Some(ResearchPrintJob::Image(payload)) if payload == bytes)
        );
        let mut other = item.clone();
        other.id = uuid::Uuid::new_v4();
        split(&mut viewer, &other, item);
        split(&mut viewer, item, item);
        assert_eq!(state(&mut viewer, 0), 0);

        let root = std::env::temp_dir().join(format!("scribbler-rit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&root)?;
        let path = root.join("Images.scbr");
        project.write_new(&path).map_err(std::io::Error::other)?;
        let reopened = Project::read(&path).map_err(std::io::Error::other)?;
        let item = reopened.get(id).unwrap();
        let exported = root.join("Exported.png");
        scribbler::interchange::export_attachment(&item.attachments[0], &exported)?;
        assert_eq!(std::fs::read(exported)?, bytes);
        std::fs::remove_dir_all(root)?;
        let mut reopened_viewer = MediaViewer::default();
        split(&mut reopened_viewer, item, item);
        assert_eq!(state(&mut reopened_viewer, 0), 0);
        Ok(())
    }
}
