use super::{
    AuthorInfo, CompileSection, CompileSettings, converter,
    multimarkdown_html::{Images, prepare_source, publish_document},
    pandoc_word,
};
use crate::project::Project;
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const SOURCE: &str = "manuscript.md";
const OUTPUT: &str = "manuscript.xml";

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct PandocDocBookSettings {
    pub heading_shift: i8,
    pub retain_source: bool,
}

impl PandocDocBookSettings {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn folder_destination(&self, xml: &Path) -> Option<PathBuf> {
        self.retain_source.then(|| xml.with_extension(""))
    }
}

pub struct PandocDocBook {
    executable: PathBuf,
    settings: PandocDocBookSettings,
    source: String,
    images: Images,
}

impl CompileSettings {
    pub fn prepare_pandoc_docbook<'a>(
        &self,
        project: &Project,
        items: impl Iterator<Item = CompileSection<'a>>,
        title_fallback: &str,
        author_defaults: Option<&AuthorInfo>,
    ) -> io::Result<PandocDocBook> {
        let executable = pandoc_word::discover().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Install Pandoc and make it available on PATH to compile Pandoc DocBook.",
            )
        })?;
        let mut renderer =
            self.renderer_with_author_defaults(project, title_fallback, author_defaults);
        let (source, images) = prepare_source(&mut renderer, &items.collect::<Vec<_>>())?;
        Ok(PandocDocBook {
            executable,
            settings: self.pandoc_docbook,
            source,
            images,
        })
    }
}

impl PandocDocBook {
    pub fn publish(
        mut self,
        destination: &Path,
        replace_folder: bool,
    ) -> io::Result<(PathBuf, Option<String>)> {
        let (xml, diagnostics) = self.convert().map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Could not convert Markdown to Pandoc DocBook: {error}"),
            )
        })?;
        let folder = self.settings.folder_destination(destination);
        if folder.is_some() {
            self.images
                .push((SOURCE.to_owned(), self.source.into_bytes()));
        }
        let path = publish_document(
            destination,
            folder,
            replace_folder.then_some(false),
            &xml,
            &self.images,
        )
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Could not publish Pandoc DocBook: {error}"),
            )
        })?;
        Ok((path, diagnostics))
    }

    fn convert(&self) -> io::Result<(Vec<u8>, Option<String>)> {
        let staging = converter::Staging::create(&std::env::temp_dir(), "docbook")?;
        fs::write(staging.0.join(SOURCE), &self.source)?;
        for (name, bytes) in &self.images {
            fs::write(staging.0.join(name), bytes)?;
        }
        let mut command = Command::new(&self.executable);
        command
            .current_dir(&staging.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .args([
                "--sandbox",
                "--from=markdown",
                "--to=docbook",
                "--standalone",
                "--output",
                OUTPUT,
            ]);
        if self.settings.heading_shift != 0 {
            command
                .arg("--shift-heading-level-by")
                .arg(self.settings.heading_shift.to_string());
        }
        let output = command.arg(SOURCE).output().map_err(|error| {
            io::Error::new(error.kind(), format!("Could not start Pandoc: {error}"))
        })?;
        let diagnostics = String::from_utf8_lossy(&output.stderr);
        let diagnostics = diagnostics.trim();
        let detail = |message: String| {
            io::Error::other(if diagnostics.is_empty() {
                message
            } else {
                format!("{message} {diagnostics}")
            })
        };
        if !output.status.success() {
            return Err(detail(format!("Pandoc exited with {}.", output.status)));
        }
        let path = staging.0.join(OUTPUT);
        if !fs::symlink_metadata(&path).is_ok_and(|file| file.is_file() && file.len() > 0) {
            return Err(detail(
                "Pandoc did not produce a DocBook document.".to_owned(),
            ));
        }
        let xml = fs::read(path)?;
        Ok((
            xml,
            (!diagnostics.is_empty()).then(|| diagnostics.to_owned()),
        ))
    }
}
