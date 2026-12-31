use std::{
    collections::BTreeSet,
    fmt::Write as _,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

const ROOT_RELATIONSHIPS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#;

const CONTENT_TYPES_START: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Default Extension="png" ContentType="image/png"/>
<Default Extension="jpg" ContentType="image/jpeg"/>
<Default Extension="jpeg" ContentType="image/jpeg"/>
"#;

pub(super) fn write(parts: Vec<(String, Vec<u8>)>, destination: &Path) -> io::Result<()> {
    let content_types = content_types(&parts)?;
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let staging = Staging::create(parent)?;
    for (name, bytes) in parts {
        let member = staging.0.join(name);
        fs::create_dir_all(
            member
                .parent()
                .expect("a part belongs to the staging directory"),
        )?;
        fs::write(member, bytes)?;
    }
    fs::create_dir(staging.0.join("_rels"))?;
    fs::write(staging.0.join("_rels/.rels"), ROOT_RELATIONSHIPS)?;
    fs::write(staging.0.join("[Content_Types].xml"), content_types)?;

    let output = Command::new("/usr/bin/zip")
        .current_dir(&staging.0)
        .env_remove("ZIPOPT")
        .args([
            "-q",
            "-X",
            "-D",
            "-r",
            "package.zip",
            "[Content_Types].xml",
            "_rels",
            "word",
        ])
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "/usr/bin/zip exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let archive = staging.0.join("package.zip");
    fs::File::open(&archive)?.sync_all()?;
    fs::rename(archive, destination)
}

fn content_types(parts: &[(String, Vec<u8>)]) -> io::Result<String> {
    let mut manifest = CONTENT_TYPES_START.to_owned();
    let mut names = BTreeSet::new();
    for (name, _) in parts {
        let media_type = match name.as_str() {
            "word/document.xml" => Some(
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
            ),
            "word/comments.xml" => {
                Some("application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml")
            }
            "word/footnotes.xml" => {
                Some("application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml")
            }
            "word/footer1.xml" => {
                Some("application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml")
            }
            "word/styles.xml" => {
                Some("application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml")
            }
            "word/_rels/document.xml.rels" => None,
            name if is_media_part(name) => None,
            _ => return Err(invalid("Invalid DOCX part path.")),
        };
        if !names.insert(name.to_ascii_lowercase()) {
            return Err(invalid("Duplicate DOCX part path."));
        }
        if let Some(media_type) = media_type {
            writeln!(
                manifest,
                r#"<Override PartName="/{name}" ContentType="{media_type}"/>"#
            )
            .expect("writing to a String succeeds");
        }
    }
    if !names.contains("word/document.xml") {
        return Err(invalid("The DOCX package is missing its document."));
    }
    manifest.push_str("</Types>");
    Ok(manifest)
}

fn is_media_part(name: &str) -> bool {
    name.strip_prefix("word/media/")
        .and_then(|file| file.rsplit_once('.'))
        .is_some_and(|(stem, extension)| {
            !stem.is_empty()
                && stem
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                && matches!(extension, "png" | "jpg" | "jpeg")
        })
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

struct Staging(PathBuf);

impl Staging {
    fn create(parent: &Path) -> io::Result<Self> {
        let path = parent.join(format!(".scribbler-docx-{}", uuid::Uuid::new_v4()));
        let mut directory = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt as _;
            directory.mode(0o700);
        }
        directory.create(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unzip(archive: &Path, option: &str, member: Option<&str>) -> Vec<u8> {
        let mut command = Command::new("/usr/bin/unzip");
        command.arg(option).arg(archive);
        if let Some(member) = member {
            command.arg(member);
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    }

    #[test]
    fn docx_package_registers_parts_and_preserves_destination_on_invalid_paths() -> io::Result<()> {
        let fixture = Staging::create(&std::env::temp_dir())?;
        let destination = fixture.0.join("test.docx");
        let parts = [
            ("word/document.xml", b"<document/>".as_slice()),
            ("word/comments.xml", b"<comments/>"),
            ("word/footnotes.xml", b"<footnotes/>"),
            ("word/styles.xml", b"<styles/>"),
            ("word/_rels/document.xml.rels", b"<relationships/>"),
            ("word/media/image1.png", b"image fixture"),
        ];
        let entries = parts
            .into_iter()
            .map(|(path, data)| (path.to_owned(), data.to_vec()))
            .collect();
        write(entries, &destination)?;
        let listing = unzip(&destination, "-Z1", None);
        let listing = String::from_utf8(listing).unwrap();
        for path in ["[Content_Types].xml", "_rels/.rels"]
            .into_iter()
            .chain(parts.map(|(path, _)| path))
        {
            assert!(listing.lines().any(|entry| entry == path), "{path}");
        }
        assert_eq!(
            unzip(&destination, "-p", Some("word/media/image1.png")),
            b"image fixture"
        );
        let manifest = unzip(&destination, "-p", Some("*Content_Types].xml"));
        let manifest = std::str::from_utf8(&manifest).unwrap();
        let manifest = roxmltree::Document::parse(manifest).unwrap();
        for name in ["document", "comments", "footnotes", "styles"] {
            assert!(manifest.descendants().any(|node| {
                node.tag_name().name() == "Override"
                    && node.attribute("PartName") == Some(&format!("/word/{name}.xml"))
            }));
        }
        let relationships = unzip(&destination, "-p", Some("_rels/.rels"));
        let relationships = std::str::from_utf8(&relationships).unwrap();
        let relationships = roxmltree::Document::parse(relationships).unwrap();
        assert!(relationships.descendants().any(|node| {
            node.tag_name().name() == "Relationship"
                && node.attribute("Target") == Some("word/document.xml")
        }));

        let original = fs::read(&destination)?;
        for bad in [
            "word/media/../image.png",
            "/word/image.jpg",
            "word/document.xml",
        ] {
            let error = write(
                vec![
                    ("word/document.xml".into(), Vec::new()),
                    (bad.into(), Vec::new()),
                ],
                &destination,
            )
            .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert_eq!(fs::read(&destination)?, original);
        }
        assert_eq!(fs::read_dir(&fixture.0)?.count(), 1);
        Ok(())
    }
}
