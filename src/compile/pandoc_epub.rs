use super::{
    AuthorInfo, CompileSection, CompileSettings, EbookCoverSource, converter,
    multimarkdown_html::{Images, prepare_source, publish_document},
    pandoc_word,
};
use crate::project::Project;
use serde::{Deserialize, Serialize};
use std::{
    fmt::Write as _,
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const SOURCE: &str = "manuscript.md";
const OUTPUT: &str = "manuscript.epub";
const STYLESHEET: &str = "stylesheet.css";
const FILTER: &str = "staged-resources.lua";

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum PandocEpubVersion {
    Epub2,
    #[default]
    Epub3,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct PandocEpubDesign {
    pub version: PandocEpubVersion,
    pub css: String,
}

impl PandocEpubDesign {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct PandocEpubSettings {
    pub heading_shift: i8,
    pub split_level: u8,
    pub contents: bool,
    pub contents_depth: u8,
    pub cover: EbookCoverSource,
    pub custom_identifier: bool,
    pub identifier: String,
    pub language: String,
    pub retain_source: bool,
}

impl Default for PandocEpubSettings {
    fn default() -> Self {
        Self {
            heading_shift: 0,
            split_level: 1,
            contents: false,
            contents_depth: 3,
            cover: EbookCoverSource::None,
            custom_identifier: false,
            identifier: String::new(),
            language: String::new(),
            retain_source: false,
        }
    }
}

impl PandocEpubSettings {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn folder_destination(&self, ebook: &Path) -> Option<PathBuf> {
        self.retain_source.then(|| ebook.with_extension(""))
    }
}

pub struct PandocEpub {
    executable: PathBuf,
    settings: PandocEpubSettings,
    design: PandocEpubDesign,
    source: String,
    resources: Images,
    cover: Option<String>,
}

impl CompileSettings {
    pub fn prepare_pandoc_epub<'a>(
        &self,
        project: &Project,
        items: impl Iterator<Item = CompileSection<'a>>,
        title_fallback: &str,
        author_defaults: Option<&AuthorInfo>,
    ) -> io::Result<PandocEpub> {
        let executable = pandoc_word::discover().ok_or_else(unavailable)?;
        let mut renderer =
            self.renderer_with_author_defaults(project, title_fallback, author_defaults);
        let (source, mut resources) = prepare_source(&mut renderer, &items.collect::<Vec<_>>())?;
        let mut filter = String::from("local staged = {\n");
        for (name, _) in &resources {
            writeln!(filter, "  [{}] = true,", lua_string(name)).unwrap();
        }

        let cover = self
            .cover_bytes_for(project, self.pandoc_epub.cover)?
            .map(|bytes| {
                let (format, _, _) = crate::rich_text::validate_image_data(&bytes)?;
                let file = if format == image::ImageFormat::Png {
                    "cover.png"
                } else {
                    "cover.jpg"
                };
                resources.push((file.to_owned(), bytes));
                Ok::<_, io::Error>(file.to_owned())
            })
            .transpose()?;
        if !self.pandoc_epub_design.css.trim().is_empty() {
            resources.push((
                STYLESHEET.to_owned(),
                self.pandoc_epub_design.css.as_bytes().to_vec(),
            ));
        }

        let identifier = self.pandoc_epub.identifier.trim();
        let identifier = if self.pandoc_epub.custom_identifier && !identifier.is_empty() {
            identifier.to_owned()
        } else {
            format!("urn:uuid:{}", uuid::Uuid::new_v4())
        };
        let language = self.pandoc_epub.language.trim();
        let language = if language.is_empty() { "en" } else { language };
        // The EPUB writer reads explicit cover and stylesheet files directly. Restrict
        // document-supplied paths to the resources staged by Compile.
        filter.push_str(
            "}\nfunction Image(image)\n\
             if staged[image.src] then return image end\n\
             io.stderr:write('[WARNING] Skipped a Markdown image that was not included in Compile.\\n')\n\
             return image.caption\nend\n\
             function Meta(meta)\n\
             meta['cover-image'] = nil\n\
             meta.css = nil\n",
        );
        writeln!(
            filter,
            "meta.identifier = pandoc.MetaString({})\nmeta.lang = pandoc.MetaString({})\n\
             meta.title = meta.title or pandoc.MetaString({})\nreturn meta\nend",
            lua_string(&identifier),
            lua_string(language),
            lua_string(title_fallback),
        )
        .unwrap();
        resources.push((FILTER.to_owned(), filter.into_bytes()));
        Ok(PandocEpub {
            executable,
            settings: self.pandoc_epub.clone(),
            design: self.pandoc_epub_design.clone(),
            source,
            resources,
            cover,
        })
    }
}

fn lua_string(value: &str) -> String {
    let mut escaped = String::from("\"");
    for byte in value.bytes() {
        write!(escaped, "\\{byte:03}").unwrap();
    }
    escaped.push('"');
    escaped
}

fn unavailable() -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        "Pandoc is unavailable. Install Pandoc and make it available on PATH to compile Pandoc EPUB.",
    )
}

impl PandocEpub {
    pub fn publish(
        mut self,
        destination: &Path,
        replace_folder: bool,
    ) -> io::Result<(PathBuf, Option<String>)> {
        let (ebook, diagnostics) = self.convert().map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Could not convert Markdown to Pandoc EPUB: {error}"),
            )
        })?;
        let folder = self.settings.folder_destination(destination);
        if folder.is_some() {
            self.resources
                .push((SOURCE.to_owned(), self.source.into_bytes()));
        }
        let path = publish_document(
            destination,
            folder,
            replace_folder.then_some(false),
            &ebook,
            &self.resources,
        )
        .map_err(|error| {
            let details = diagnostics.as_deref().unwrap_or_default();
            io::Error::new(
                error.kind(),
                format!("Could not publish Pandoc EPUB: {error} {details}")
                    .trim_end()
                    .to_owned(),
            )
        })?;
        Ok((path, diagnostics))
    }

    fn convert(&self) -> io::Result<(Vec<u8>, Option<String>)> {
        if !converter::is_executable(&self.executable) {
            return Err(unavailable());
        }
        let staging = converter::Staging::create(&std::env::temp_dir(), "pandoc-epub")?;
        fs::write(staging.0.join(SOURCE), &self.source)?;
        for (name, bytes) in &self.resources {
            fs::write(staging.0.join(name), bytes)?;
        }
        let writer = match self.design.version {
            PandocEpubVersion::Epub2 => "--to=epub2",
            PandocEpubVersion::Epub3 => "--to=epub3",
        };
        let mut command = Command::new(&self.executable);
        command
            .current_dir(&staging.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .args([
                "--from=markdown-raw_html-raw_tex-raw_attribute",
                writer,
                "--output",
                OUTPUT,
                "--lua-filter",
                FILTER,
                "--resource-path=.",
            ]);
        if let Some(cover) = &self.cover {
            command.arg("--epub-cover-image").arg(cover);
        }
        if !self.design.css.trim().is_empty() {
            command.args(["--css", STYLESHEET]);
        }
        if self.settings.heading_shift != 0 {
            command
                .arg("--shift-heading-level-by")
                .arg(self.settings.heading_shift.to_string());
        }
        if self.settings.split_level >= 2 {
            command
                .arg("--split-level")
                .arg(self.settings.split_level.to_string());
        }
        if self.settings.contents {
            command.arg("--toc");
            if self.settings.contents_depth > 0 {
                command
                    .arg("--toc-depth")
                    .arg(self.settings.contents_depth.to_string());
            }
        }
        let output = command.arg(SOURCE).output().map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound
                || !converter::is_executable(&self.executable)
            {
                unavailable()
            } else {
                io::Error::new(error.kind(), format!("Could not start Pandoc: {error}"))
            }
        })?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        let detail = |message: String| {
            io::Error::other(if stderr.is_empty() {
                message
            } else {
                format!("{message} {stderr}")
            })
        };
        if !output.status.success() {
            return Err(detail(format!("Pandoc exited with {}.", output.status)));
        }
        let path = staging.0.join(OUTPUT);
        if !fs::symlink_metadata(&path).is_ok_and(|file| file.is_file() && file.len() > 0) {
            return Err(detail("Pandoc did not produce an ebook.".to_owned()));
        }
        Ok((
            fs::read(path)?,
            (!stderr.is_empty()).then(|| stderr.to_owned()),
        ))
    }
}
