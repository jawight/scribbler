use super::{Item, Kind, Project, ResearchMediaKind};
use crate::rich_text::{
    BinderImageSource, ImageSource, InlineImage, MAX_IMAGE_BYTES, read_image_file,
    validate_image_data,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{io, path::Path};
use uuid::Uuid;

#[derive(Clone, Debug)]
pub struct BinderImageDocument {
    pub item_id: Uuid,
    pub title: String,
    pub filename: String,
}

impl BinderImageDocument {
    fn from_item(item: &Item) -> Option<Self> {
        let (filename, _) = image_document(item)?;
        Some(Self {
            item_id: item.id,
            title: item.title.clone(),
            filename: filename.into(),
        })
    }

    pub fn preferred_name(&self) -> String {
        match Path::new(&self.filename)
            .extension()
            .and_then(|ext| ext.to_str())
        {
            Some(ext) => format!("{}.{ext}", self.title),
            None => self.title.clone(),
        }
    }

    pub fn into_source(self, width: u32, height: u32) -> BinderImageSource {
        BinderImageSource {
            item_id: self.item_id,
            original_filename: self.filename,
            width,
            height,
        }
    }
}

impl Project {
    pub fn binder_image_documents(&self) -> Vec<BinderImageDocument> {
        fn collect(items: &[Item], documents: &mut Vec<BinderImageDocument>) {
            for item in items.iter().filter(|item| item.kind != Kind::Trash) {
                if let Some(document) = BinderImageDocument::from_item(item) {
                    documents.push(document);
                }
                collect(&item.children, documents);
            }
        }

        let mut documents = Vec::new();
        collect(&self.items, &mut documents);
        documents.sort_by_cached_key(|document| document.title.to_lowercase());
        documents
    }

    pub fn binder_image_document(&self, item_id: Uuid) -> Option<BinderImageDocument> {
        BinderImageDocument::from_item(self.get(item_id)?)
    }

    pub fn binder_image_bytes(&self, item_id: Uuid) -> io::Result<Vec<u8>> {
        let item = self.get(item_id).ok_or_else(unavailable)?;
        let (_, kind) = image_document(item).ok_or_else(unavailable)?;
        let bytes = if let Some(path) = &item.external_media {
            if item.external_media_requires_relink {
                return Err(unavailable());
            }
            read_image_file(path)?
        } else {
            let (index, _) = item.managed_media().ok_or_else(unavailable)?;
            let data = &item.attachments[index].data_base64;
            if data.len() > MAX_IMAGE_BYTES.div_ceil(3) * 4 {
                return Err(unavailable());
            }
            STANDARD.decode(data).map_err(io::Error::other)?
        };
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(unavailable());
        }
        if kind == ResearchMediaKind::Pdf {
            return raster_pdf(&bytes);
        }
        validate_image_data(&bytes)?;
        Ok(bytes)
    }

    pub fn inline_image_bytes(&self, image: &InlineImage) -> io::Result<Vec<u8>> {
        match &image.source {
            ImageSource::Binder(source) => self.binder_image_bytes(source.item_id),
            _ => image.read_display_bytes(),
        }
    }
}

fn image_document(item: &Item) -> Option<(&str, ResearchMediaKind)> {
    let (filename, kind) = if let Some(path) = &item.external_media {
        (
            path.file_name()?.to_str()?,
            ResearchMediaKind::from_path(path)?,
        )
    } else {
        let (index, kind) = item.managed_media()?;
        (item.attachments[index].name.as_str(), kind)
    };
    matches!(kind, ResearchMediaKind::Image | ResearchMediaKind::Pdf).then_some((filename, kind))
}

fn unavailable() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "Binder image unavailable.")
}

#[cfg(target_os = "macos")]
pub(crate) fn raster_pdf(bytes: &[u8]) -> io::Result<Vec<u8>> {
    use image::ImageEncoder as _;

    let pixels = crate::pdf_preview::Document::open(bytes)?.render(0)?;
    let [width, height] = pixels.size.map(|dimension| dimension as u32);
    let rgba: Vec<_> = pixels
        .pixels
        .iter()
        .flat_map(|pixel| pixel.to_array())
        .collect();
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(io::Error::other)?;
    Ok(png)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn raster_pdf(_bytes: &[u8]) -> io::Result<Vec<u8>> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "PDF image preview requires macOS.",
    ))
}
