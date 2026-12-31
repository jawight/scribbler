use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use super::converter::Staging;

const INPUT: &str = "manuscript.md";
const OUTPUT: &str = "manuscript.docx";
const IMAGE_FILTER: &str = "staged-images.lua";

pub(super) fn discover() -> Option<PathBuf> {
    super::converter::discover("pandoc")
}

pub(super) fn write(
    executable: &Path,
    markdown: &str,
    images: &[(String, Vec<u8>)],
    toc_depth: Option<u8>,
    destination: &Path,
) -> io::Result<Option<String>> {
    if !executable.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Pandoc must have an absolute executable path.",
        ));
    }
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let staging = Staging::create(parent, "pandoc")?;
    fs::write(staging.0.join(INPUT), markdown)?;

    let mut filter = String::from("local staged = {\n");
    for (index, (name, bytes)) in images.iter().enumerate() {
        if !valid_image_name(name) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Invalid Pandoc image name {name:?}."),
            ));
        }
        let (extension, media_type) = match image::guess_format(bytes) {
            Ok(image::ImageFormat::Png) => ("png", "image/png"),
            Ok(image::ImageFormat::Jpeg) => ("jpg", "image/jpeg"),
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Unsupported Pandoc image format for {name:?}."),
                ));
            }
        };
        let staged_name = format!("asset-{index}.{extension}");
        fs::File::create_new(staging.0.join(&staged_name))?.write_all(bytes)?;
        filter.push_str(&format!(
            "  [\"{name}\"] = {{ \"{staged_name}\", \"{media_type}\" }},\n"
        ));
    }
    // The sandboxed writer can embed media from the filter's allowlist without reading files.
    filter.push_str(
        "}\nfunction Image(image)\n\
         local asset = staged[image.src]\n\
         if asset then\n\
             local file = assert(io.open(asset[1], 'rb'))\n\
             pandoc.mediabag.insert(asset[1], asset[2], file:read('*a'))\n\
             file:close()\n\
             image.src = asset[1]\n\
             return image\n\
         end\n\
         io.stderr:write('[WARNING] Skipped a Markdown image that was not included in Compile.\\n')\n\
         return image.caption\nend\n",
    );
    fs::write(staging.0.join(IMAGE_FILTER), filter)?;

    let mut command = Command::new(executable);
    command
        .current_dir(&staging.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    command.args([
        "--sandbox",
        "--from=markdown",
        "--to=docx",
        "--output",
        OUTPUT,
        "--lua-filter",
        IMAGE_FILTER,
    ]);
    if let Some(depth) = toc_depth {
        command
            .args(["--toc", "--toc-depth"])
            .arg(depth.to_string());
    }
    let output = command.arg(INPUT).output().map_err(|error| {
        io::Error::new(error.kind(), format!("Could not start Pandoc: {error}"))
    })?;
    let diagnostics = String::from_utf8_lossy(&output.stderr);
    let diagnostics = diagnostics.trim();
    if !output.status.success() {
        let status = output.status;
        let message = if diagnostics.is_empty() {
            format!("Pandoc exited with {status}.")
        } else {
            format!("Pandoc exited with {status}: {diagnostics}")
        };
        return Err(io::Error::other(message));
    }
    let staged_output = staging.0.join(OUTPUT);
    let metadata = fs::symlink_metadata(&staged_output).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Pandoc did not produce a Word document: {error}"),
        )
    })?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(io::Error::other("Pandoc did not produce a Word document."));
    }
    fs::File::open(&staged_output)?.sync_all()?;
    fs::rename(staged_output, destination).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("Could not publish the Pandoc Word document: {error}"),
        )
    })?;
    Ok((!diagnostics.is_empty()).then(|| diagnostics.to_owned()))
}

fn valid_image_name(name: &str) -> bool {
    let stem = match name.rsplit_once('.') {
        Some((stem, "png" | "jpg" | "jpeg")) => stem,
        Some(_) => return false,
        None => name,
    };
    !stem.is_empty()
        && stem
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    #[test]
    fn publishes_only_after_success_and_preserves_diagnostics() -> io::Result<()> {
        let fixture = Staging::create(&std::env::temp_dir(), "pandoc")?;
        let converter = fixture.0.join("pandoc");
        let destination = fixture.0.join("export.docx");
        let images = [("image-1".to_owned(), b"\x89PNG\r\n\x1a\n".to_vec())];
        fs::write(
            &converter,
            "#!/bin/sh\n\
             set -eu\n\
             test \"$*\" = '--sandbox --from=markdown --to=docx --output manuscript.docx --lua-filter staged-images.lua --toc --toc-depth 1 manuscript.md'\n\
             test \"$(cat manuscript.md)\" = '# Chapter'\n\
             test -s asset-0.png\n\
             test -s staged-images.lua\n\
             printf document > manuscript.docx\n\
             printf 'converter warning\\n' >&2\n",
        )?;
        fs::set_permissions(&converter, fs::Permissions::from_mode(0o700))?;
        let warnings = write(&converter, "# Chapter", &images, Some(1), &destination)?;
        assert_eq!(warnings.as_deref(), Some("converter warning"));
        assert_eq!(fs::read(&destination)?, b"document");

        fs::write(
            &converter,
            "#!/bin/sh\nprintf incomplete > manuscript.docx\nprintf 'converter failure\\n' >&2\nexit 1\n",
        )?;
        let error = write(&converter, "# Chapter", &images, Some(1), &destination)
            .expect_err("failed conversion");
        assert!(error.to_string().contains("converter failure"));
        assert_eq!(fs::read(&destination)?, b"document");
        assert_eq!(fs::read_dir(fixture.0.as_path())?.count(), 2);
        Ok(())
    }
}
