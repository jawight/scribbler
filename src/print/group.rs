use super::PageLayout;
use serde::{Deserialize, Serialize};
use std::{io, path::Path};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct PrintFont {
    pub family: String,
    pub size: u16,
}

impl Default for PrintFont {
    fn default() -> Self {
        Self {
            family: "Helvetica".into(),
            size: 11,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct GroupPrintOptions {
    pub board: BoardPrintOptions,
    pub outline: OutlinePrintOptions,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct BoardPrintOptions {
    pub titles: bool,
    pub bold_titles: bool,
    pub label_colors: bool,
    pub numbers: bool,
    pub keywords: bool,
    pub omit_without_synopsis: bool,
    pub cutting_guides: bool,
    pub force_landscape: bool,
    pub font: PrintFont,
}

impl Default for BoardPrintOptions {
    fn default() -> Self {
        Self {
            titles: true,
            bold_titles: false,
            label_colors: false,
            numbers: false,
            keywords: false,
            omit_without_synopsis: false,
            cutting_guides: false,
            force_landscape: false,
            font: PrintFont::default(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct OutlinePrintOptions {
    pub heading: bool,
    pub synopsis: bool,
    pub numbers: bool,
    pub keywords: bool,
    pub labels: bool,
    pub status: bool,
    pub custom_fields: bool,
    pub word_count: bool,
    pub character_count: bool,
    pub word_target: bool,
    pub character_target: bool,
    pub indentation: bool,
    pub font: Option<PrintFont>,
}

impl Default for OutlinePrintOptions {
    fn default() -> Self {
        Self {
            heading: false,
            synopsis: true,
            numbers: false,
            keywords: false,
            labels: false,
            status: false,
            custom_fields: false,
            word_count: false,
            character_count: false,
            word_target: false,
            character_target: false,
            indentation: true,
            font: None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum GroupPrintJob {
    Board(Vec<PrintCard>),
    Outline {
        heading: String,
        entries: Vec<PrintOutlineEntry>,
        font: PrintFont,
    },
}

#[cfg(target_os = "macos")]
impl GroupPrintJob {
    pub(super) fn landscape(&self, layout: &PageLayout, options: &GroupPrintOptions) -> bool {
        layout.landscape || matches!(self, Self::Board(_)) && options.board.force_landscape
    }
}

#[derive(Clone, Debug, Default)]
pub struct PrintCard {
    pub title: String,
    pub synopsis: String,
    pub keywords: Vec<String>,
    pub label_color: Option<[u8; 3]>,
    pub image: Option<Vec<u8>>,
}

#[derive(Clone, Debug, Default)]
pub struct PrintOutlineEntry {
    pub title: String,
    pub depth: usize,
    pub synopsis: String,
    pub keywords: Vec<String>,
    pub label: Option<String>,
    pub label_color: Option<[u8; 3]>,
    pub status: Option<String>,
    pub custom_fields: Vec<(String, String)>,
    pub words: usize,
    pub characters: usize,
    pub word_target: Option<usize>,
    pub character_target: Option<usize>,
}

pub fn write_group_pdf(
    job: &GroupPrintJob,
    layout: &PageLayout,
    options: &GroupPrintOptions,
    path: &Path,
) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        super::macos::render_group(job, layout, options, |pdf| {
            crate::writing::write_output(pdf, path)
        })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (job, layout, options, path);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Print output requires macOS.",
        ))
    }
}

pub fn show_group_print_panel(
    job: &GroupPrintJob,
    layout: &PageLayout,
    options: &GroupPrintOptions,
    job_name: &str,
) -> io::Result<bool> {
    #[cfg(target_os = "macos")]
    {
        let mut printed = false;
        super::macos::render_group(job, layout, options, |pdf| {
            let paper = (layout.paper, job.landscape(layout, options));
            printed = super::print_pdf_with_paper(pdf, Some(paper), Some(job_name))?;
            Ok(())
        })?;
        Ok(printed)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (job, layout, options, job_name);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Printing requires macOS.",
        ))
    }
}
