use super::{
    AuthorInfo, CompileFormat, CompileSection, CompileSettings, PreparedWordImage, converter,
};
use crate::{interchange::export_directory, project::Project};
use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub struct MultiMarkdownWebPage {
    source: String,
    images: Vec<(String, Vec<u8>)>,
    compatibility: bool,
}

impl CompileSettings {
    pub fn multimarkdown_html_available() -> bool {
        converter::discover("multimarkdown").is_some()
    }

    pub fn prepare_multimarkdown_web_page<'a>(
        &self,
        project: &Project,
        items: impl Iterator<Item = CompileSection<'a>>,
        title_fallback: &str,
        author_defaults: Option<&AuthorInfo>,
    ) -> io::Result<MultiMarkdownWebPage> {
        if self.format != CompileFormat::MultiMarkdownWebPage {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Select MultiMarkdown Web Page for this export.",
            ));
        }
        let mut renderer =
            self.renderer_with_author_defaults(project, title_fallback, author_defaults);
        let (source, images) = prepare_source(&mut renderer, &items.collect::<Vec<_>>())?;
        Ok(MultiMarkdownWebPage {
            source,
            images,
            compatibility: self.multimarkdown_compatibility,
        })
    }
}

pub(super) type Images = Vec<(String, Vec<u8>)>;

pub(super) fn prepare_source(
    renderer: &mut super::CompileRenderer<'_>,
    items: &[CompileSection<'_>],
) -> io::Result<(String, Images)> {
    let mut images = Vec::new();
    let mut source = renderer
        .render_sections_with_images(items, &mut images)
        .join("\n\n");
    let images = images
        .into_iter()
        .map(|(name, image)| {
            let image = PreparedWordImage::load_in_project(0, image, Some(renderer.project))?;
            let extension = if image.format == image::ImageFormat::Png {
                "png"
            } else {
                "jpg"
            };
            let file = format!("{name}.{extension}");
            source = source.replace(&format!("]({name})"), &format!("]({file})"));
            Ok((file, image.bytes))
        })
        .collect::<io::Result<_>>()?;
    Ok((source, images))
}

impl MultiMarkdownWebPage {
    pub fn folder_destination(&self, html_path: &Path) -> Option<PathBuf> {
        (!self.images.is_empty()).then(|| html_path.with_extension(""))
    }

    /// Returns the published HTML path and any converter warnings.
    /// An occupied image export folder requires an explicit preservation choice.
    pub fn publish(
        &self,
        html_path: &Path,
        preserve_folder_files: Option<bool>,
    ) -> io::Result<(PathBuf, Option<String>)> {
        self.publish_with_converter(
            converter::discover("multimarkdown").as_deref(),
            html_path,
            preserve_folder_files,
        )
    }

    fn publish_with_converter(
        &self,
        executable: Option<&Path>,
        html_path: &Path,
        preserve_folder_files: Option<bool>,
    ) -> io::Result<(PathBuf, Option<String>)> {
        let executable = executable.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Install MultiMarkdown and make it available on PATH to compile a MultiMarkdown Web Page.",
            )
        })?;
        // Run the converter independently of the output location so a destination
        // permission error cannot be mistaken for a conversion error.
        let (html, warnings) = self.convert(executable)?;
        let result = self.publish_html(html_path, preserve_folder_files, &html);
        result.map(|path| (path, warnings)).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Could not publish the MultiMarkdown Web Page: {error}"),
            )
        })
    }

    fn convert(&self, executable: &Path) -> io::Result<(Vec<u8>, Option<String>)> {
        convert(executable, &self.source, "html", self.compatibility, &[])
    }

    fn publish_html(
        &self,
        html_path: &Path,
        preserve_folder_files: Option<bool>,
        html: &[u8],
    ) -> io::Result<PathBuf> {
        publish_document(
            html_path,
            self.folder_destination(html_path),
            preserve_folder_files,
            html,
            &self.images,
        )
    }
}

pub(super) fn publish_document(
    destination: &Path,
    folder: Option<PathBuf>,
    preserve_folder_files: Option<bool>,
    document: &[u8],
    images: &[(String, Vec<u8>)],
) -> io::Result<PathBuf> {
    publish_document_with_sidecars(
        destination,
        folder,
        preserve_folder_files,
        document,
        images,
        generated_image_name,
    )
}

pub(super) fn publish_document_with_sidecars(
    destination: &Path,
    folder: Option<PathBuf>,
    preserve_folder_files: Option<bool>,
    document: &[u8],
    images: &[(String, Vec<u8>)],
    obsolete_sidecar: fn(&std::ffi::OsStr) -> bool,
) -> io::Result<PathBuf> {
    let name = destination
        .file_name()
        .ok_or_else(|| io::Error::other("Choose an output filename."))?;
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut staging = converter::Staging::create(parent, "compile-output")?;
    let Some(folder) = folder else {
        let staged_file = staging.0.join("document");
        fs::write(&staged_file, document)?;
        fs::rename(staged_file, destination)?;
        return Ok(destination.to_path_buf());
    };
    let package = staging.0.join("output");
    fs::create_dir(&package)?;
    let existing = match fs::symlink_metadata(&folder) {
        Ok(metadata) if metadata.is_dir() => Some(metadata),
        Ok(_) => {
            return Err(io::Error::other(
                "The image export destination must be a folder.",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    if existing.is_some() {
        match preserve_folder_files {
            Some(true) => copy_preserved_files(
                &folder,
                &package,
                Some(GeneratedFiles {
                    document: name,
                    resources: images,
                    obsolete_sidecar,
                }),
            )?,
            Some(false) => {}
            None => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "Confirm reuse of the existing image export folder.",
                ));
            }
        }
    }
    fs::File::create_new(package.join(name))?.write_all(document)?;
    for (file, bytes) in images {
        fs::File::create_new(package.join(file))?.write_all(bytes)?;
    }
    if let Some(existing) = existing {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            let identity = |metadata: &fs::Metadata| {
                (
                    metadata.dev(),
                    metadata.ino(),
                    metadata.mtime(),
                    metadata.mtime_nsec(),
                )
            };
            let mut retain = false;
            let result = crate::file_exchange::replace_verified(
                &package,
                &folder,
                |path| {
                    let actual = fs::symlink_metadata(path)?;
                    if actual.is_dir() && identity(&actual) == identity(&existing) {
                        Ok(())
                    } else {
                        Err(io::Error::other(
                            "The export folder changed during publication.",
                        ))
                    }
                },
                &mut retain,
                export_directory::exchange_directories,
            );
            if result.is_err() && retain {
                staging.retain();
            }
            result?;
        }
        #[cfg(not(unix))]
        export_directory::exchange_directories(&package, &folder)?;
    } else {
        export_directory::rename_exclusive(&package, &folder)?;
    }
    Ok(folder.join(name))
}

pub(super) fn convert(
    executable: &Path,
    source: &str,
    format: &str,
    compatibility: bool,
    images: &[(String, Vec<u8>)],
) -> io::Result<(Vec<u8>, Option<String>)> {
    convert_with_options(executable, source, format, compatibility, images, &[])
}

pub(super) fn convert_with_options(
    executable: &Path,
    source: &str,
    format: &str,
    compatibility: bool,
    files: &[(String, Vec<u8>)],
    options: &[&str],
) -> io::Result<(Vec<u8>, Option<String>)> {
    let staging = converter::Staging::create(&std::env::temp_dir(), "multimarkdown")?;
    let input = staging.0.join("manuscript.md");
    fs::write(&input, source)?;
    for (name, bytes) in files {
        fs::write(staging.0.join(name), bytes)?;
    }
    let mut command = Command::new(executable);
    command
        .current_dir(&staging.0)
        .args(["--to", format])
        .args(options)
        .stderr(Stdio::piped());
    if format == "html" {
        command.stdin(fs::File::open(input)?);
    } else {
        command.arg("--notransclude").arg(input);
    }
    if compatibility {
        command.arg("--compatibility");
    }
    let output = command.output().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Could not run MultiMarkdown: {error}"),
        )
    })?;
    let diagnostics = String::from_utf8_lossy(&output.stderr);
    let diagnostics = diagnostics.trim();
    if !output.status.success() {
        let status = output.status;
        let detail = if diagnostics.is_empty() {
            format!("MultiMarkdown converter exited with {status}.")
        } else {
            format!("MultiMarkdown converter exited with {status}: {diagnostics}")
        };
        return Err(io::Error::other(detail));
    }
    Ok((
        output.stdout,
        (!diagnostics.is_empty()).then(|| diagnostics.to_owned()),
    ))
}

struct GeneratedFiles<'a> {
    document: &'a std::ffi::OsStr,
    resources: &'a [(String, Vec<u8>)],
    obsolete_sidecar: fn(&std::ffi::OsStr) -> bool,
}

fn copy_preserved_files(
    from: &Path,
    to: &Path,
    generated: Option<GeneratedFiles<'_>>,
) -> io::Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        let kind = entry.file_type()?;
        if generated.as_ref().is_some_and(|files| {
            name == files.document
                || (files.obsolete_sidecar)(&name)
                || files
                    .resources
                    .iter()
                    .any(|(file, _)| name == std::ffi::OsStr::new(file))
        }) && kind.is_file()
        {
            continue;
        }
        let output = to.join(name);
        if kind.is_dir() {
            fs::create_dir(&output)?;
            copy_preserved_files(&entry.path(), &output, None)?;
            fs::set_permissions(output, entry.metadata()?.permissions())?;
        } else if kind.is_file() {
            fs::copy(entry.path(), output)?;
        } else if kind.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(fs::read_link(entry.path())?, output)?;
            #[cfg(not(unix))]
            return Err(io::Error::other(
                "Cannot preserve a symbolic link in this export folder.",
            ));
        } else {
            return Err(io::Error::other(
                "Cannot preserve a special file in this export folder.",
            ));
        }
    }
    Ok(())
}

fn generated_image_name(name: &std::ffi::OsStr) -> bool {
    let Some((stem, extension)) = name.to_str().and_then(|name| name.rsplit_once('.')) else {
        return false;
    };
    let Some((id, index)) = stem
        .strip_prefix("scribbler-image-")
        .and_then(|name| name.split_once('-'))
    else {
        return false;
    };
    matches!(extension, "png" | "jpg")
        && id.len() == 32
        && uuid::Uuid::parse_str(id).is_ok()
        && !index.is_empty()
        && index.bytes().all(|byte| byte.is_ascii_digit())
}
