use crate::ToolbarIcon;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use eframe::egui;
use scribbler::{
    project::Project,
    rich_text::{ImageSource, InlineImage, read_image_file},
};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct ImagePreview {
    id: Option<Uuid>,
    texture: Option<egui::TextureHandle>,
    error: Option<String>,
}

impl ImagePreview {
    pub(super) fn show(&mut self, ui: &mut egui::Ui, project: &Project, image: &InlineImage) {
        if self.id != Some(image.id) {
            self.id = Some(image.id);
            self.texture = project
                .inline_image_bytes(image)
                .and_then(|bytes| crate::rich_view::decode_image(&bytes))
                .ok()
                .map(|pixels| {
                    ui.ctx().load_texture(
                        format!("Story Plan {}", image.id),
                        pixels,
                        egui::TextureOptions::LINEAR,
                    )
                });
        }
        if let Some(texture) = &self.texture {
            ui.add(
                egui::Image::new(texture)
                    .max_size(egui::vec2(260.0, 180.0))
                    .alt_text(&image.name),
            );
        } else {
            ui.weak("Image unavailable");
        }
    }
}

pub(super) fn image_controls(
    ui: &mut egui::Ui,
    project: &Project,
    image: &mut Option<InlineImage>,
    preview: &mut ImagePreview,
) {
    if let Some(image) = image.as_ref() {
        preview.show(ui, project, image);
    }
    ui.horizontal_wrapped(|ui| {
        if ui.button("Embed Image…").clicked() {
            embed_image(image, preview);
        }
        ui.menu_button("Link Binder Image", |ui| {
            binder_image_choices(ui, project, image, preview);
        });
        if image.is_some()
            && ToolbarIcon::Trash
                .action(ui, "Remove Image", true)
                .clicked()
        {
            *image = None;
            preview.error = None;
        }
    });
    if let Some(error) = &preview.error {
        ui.weak(error);
    }
}

fn embed_image(image: &mut Option<InlineImage>, preview: &mut ImagePreview) {
    let Some(path) = rfd::FileDialog::new()
        .add_filter("Images", &["png", "jpg", "jpeg"])
        .pick_file()
    else {
        return;
    };
    preview.error = None;
    match read_image_file(&path).and_then(|bytes| {
        crate::rich_view::decode_image(&bytes)?;
        Ok(bytes)
    }) {
        Ok(bytes) => {
            *image = Some(InlineImage {
                id: Uuid::new_v4(),
                anchor: 0,
                name: path.file_name().map_or_else(
                    || "Image".into(),
                    |name| name.to_string_lossy().into_owned(),
                ),
                source: ImageSource::Embedded(STANDARD.encode(bytes).into()),
                equation: None,
            });
        }
        Err(error) => preview.error = Some(error.to_string()),
    }
}

fn binder_image_choices(
    ui: &mut egui::Ui,
    project: &Project,
    image: &mut Option<InlineImage>,
    preview: &mut ImagePreview,
) {
    egui::ScrollArea::vertical()
        .max_height(220.0)
        .show(ui, |ui| {
            let sources = project.binder_image_documents();
            if sources.is_empty() {
                ui.weak("No Binder images available");
            }
            for source in sources {
                if ui.button(&source.title).clicked() {
                    *image = Some(InlineImage {
                        id: Uuid::new_v4(),
                        anchor: 0,
                        name: source.title.clone(),
                        source: ImageSource::Binder(source.into_source(1, 1)),
                        equation: None,
                    });
                    preview.error = None;
                    ui.close();
                }
            }
        });
}
