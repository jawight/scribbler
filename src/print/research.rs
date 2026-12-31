use super::PageLayout;
use serde::{Deserialize, Serialize};
use std::io;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageScale {
    #[default]
    ActualSize,
    ScaleToFit,
}

impl ImageScale {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

pub enum ResearchPrintJob<'a> {
    Image(&'a [u8]),
    Pdf {
        bytes: &'a [u8],
        first_page_size: (f64, f64),
    },
}

pub fn show_research_print_panel(
    job: ResearchPrintJob<'_>,
    layout: &PageLayout,
    image_scale: ImageScale,
    name: &str,
) -> io::Result<bool> {
    #[cfg(target_os = "macos")]
    match job {
        ResearchPrintJob::Image(bytes) => {
            let mut printed = false;
            super::macos::render_image(bytes, layout, image_scale, |pdf| {
                printed = super::print_pdf_with_paper(
                    pdf,
                    Some((layout.paper, layout.landscape)),
                    Some(name),
                )?;
                Ok(())
            })?;
            Ok(printed)
        }
        ResearchPrintJob::Pdf {
            bytes,
            first_page_size,
        } => super::print_pdf_with_settings(
            bytes,
            Some((first_page_size, layout.landscape)),
            true,
            Some(name),
        ),
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (job, layout, image_scale, name);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Printing requires macOS.",
        ))
    }
}
