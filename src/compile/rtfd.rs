use super::{rtf, word_processing::Section};
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct RtfdMetadata {
    pub keywords: String,
    pub subjects: String,
}

impl RtfdMetadata {
    pub(super) fn is_empty(&self) -> bool {
        self.keywords.is_empty() && self.subjects.is_empty()
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RtfdEndnotePlacement {
    #[default]
    DocumentEnd,
    BeforePageBreaks,
    BeforeLastPageBreak,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct RtfdEndnotes {
    pub placement: RtfdEndnotePlacement,
    pub single_spacing: bool,
    pub section_headings: bool,
    pub separator: bool,
}

impl RtfdEndnotes {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

pub(super) struct Document<'a> {
    pub title: &'a str,
    pub author: &'a str,
    pub metadata: &'a RtfdMetadata,
    pub endnotes: RtfdEndnotes,
    pub marker: &'a str,
    pub section_titles: Vec<&'a str>,
}

pub(super) fn write(
    sections: &[Section<'_>],
    default_footer: bool,
    layout: Option<&crate::print::PageLayout>,
    document: &Document<'_>,
    destination: &Path,
) -> io::Result<()> {
    let publish = || {
        let parent = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let staged = parent.join(format!(".scribbler-compile-{}.rtfd", uuid::Uuid::new_v4()));
        fs::create_dir(&staged)?;
        let result = (|| {
            let mut assets = Vec::new();
            let body =
                rtf::package_document(sections, default_footer, layout, document, &mut assets);
            crate::writing::write_output(body.as_bytes(), &staged.join("TXT.rtf"))?;
            for (name, bytes) in assets {
                crate::writing::write_output(bytes, &staged.join(name))?;
            }
            match fs::symlink_metadata(destination) {
                Ok(metadata)
                    if metadata.is_dir()
                        && fs::symlink_metadata(destination.join("TXT.rtf"))
                            .is_ok_and(|entry| entry.is_file()) =>
                {
                    crate::file_exchange::exchange_files(&staged, destination)
                }
                Ok(_) => Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Destination is occupied by something other than an RTFD package.",
                )),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    fs::rename(&staged, destination)
                }
                Err(error) => Err(error),
            }
        })();
        let _ = fs::remove_dir_all(&staged);
        result
    };
    publish().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Could not write {}. {error}", destination.display()),
        )
    })
}
