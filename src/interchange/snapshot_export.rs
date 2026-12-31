use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
};

use crate::{
    compile,
    project::{Item, Kind, Project, Snapshot},
    rich_text::RevisionSettings,
    writing,
};

use super::{TextEncoding, export_directory};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SnapshotExportFormat {
    #[default]
    Rtf,
    Docx,
    Txt,
    Fdx,
}

impl SnapshotExportFormat {
    pub const ALL: [Self; 4] = [Self::Rtf, Self::Docx, Self::Txt, Self::Fdx];

    pub fn label(self) -> &'static str {
        match self {
            Self::Rtf => "Rich Text (RTF)",
            Self::Docx => "Word (DOCX)",
            Self::Txt => "Plain Text (TXT)",
            Self::Fdx => "Final Draft (FDX)",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Rtf => "rtf",
            Self::Docx => "docx",
            Self::Txt => "txt",
            Self::Fdx => "fdx",
        }
    }

    pub fn filename(self, title: &str) -> String {
        let name = export_directory::safe_name(title);
        export_directory::with_suffix(&name, self.extension())
    }
}

pub fn export_snapshots(
    project: &Project,
    snapshots: &[&Snapshot],
    format: SnapshotExportFormat,
    revisions: RevisionSettings,
    destination: &Path,
) -> io::Result<()> {
    let write = |snapshot: &Snapshot, path: &Path| {
        let mut item = Item::new(&snapshot.title, Kind::Text);
        item.text = snapshot.text.clone();
        item.rich_text = snapshot.rich_text.clone();
        item.script = snapshot.script.clone();
        match format {
            SnapshotExportFormat::Rtf => {
                let bytes = compile::encode_sync_rtf(
                    &item.text,
                    item.rich_text.as_ref(),
                    Some(project),
                    false,
                )?;
                writing::write_output(&bytes, path)
            }
            SnapshotExportFormat::Docx => {
                compile::export_individual_docx(Some(project), &item, false, path)
            }
            SnapshotExportFormat::Txt => super::export_text(&item, TextEncoding::Utf8, path),
            SnapshotExportFormat::Fdx => {
                compile::final_draft::export_individual(&item, revisions, path)
            }
        }
    };
    match snapshots {
        [] => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Select a snapshot to export.",
        )),
        [snapshot] => write(snapshot, destination),
        snapshots => export_directory::publish(destination, |staging| {
            let mut names = HashSet::new();
            for snapshot in snapshots {
                let name = format.filename(&snapshot.title);
                let path: PathBuf =
                    export_directory::available_path(staging, &name, &mut names, true)?;
                write(snapshot, &path)?;
            }
            Ok(())
        }),
    }
}
