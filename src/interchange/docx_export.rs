use super::{
    docx_sidecars,
    export_directory::{available_path, safe_name, with_suffix},
};
use crate::project::{Attachment, Item, Kind, Project};
use std::{collections::HashSet, fs, io, path::Path};
use uuid::Uuid;

#[derive(Clone, Copy)]
pub struct DocxExportOptions {
    pub include_subdocuments: bool,
    pub number_files: bool,
    pub remove_comments_and_annotations: bool,
    pub include_notes: bool,
    pub include_metadata: bool,
    pub include_snapshots: bool,
}

impl Default for DocxExportOptions {
    fn default() -> Self {
        Self {
            include_subdocuments: true,
            number_files: false,
            remove_comments_and_annotations: false,
            include_notes: false,
            include_metadata: false,
            include_snapshots: false,
        }
    }
}

pub struct DocxExportPlan<'a> {
    project: &'a Project,
    roots: Vec<ExportNode<'a>>,
    options: DocxExportOptions,
    suggested_name: String,
    single_file: bool,
}

struct ExportNode<'a> {
    item: &'a Item,
    body: bool,
    media: Vec<Media<'a>>,
    children: Vec<ExportNode<'a>>,
}

enum Media<'a> {
    Linked(&'a Path),
    Embedded(&'a Attachment),
}

impl Media<'_> {
    fn name(&self) -> &str {
        match self {
            Self::Linked(path) => path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Media"),
            Self::Embedded(attachment) => &attachment.name,
        }
    }

    fn write(&self, destination: &Path) -> io::Result<()> {
        match self {
            Self::Embedded(attachment) => super::export_attachment(attachment, destination),
            Self::Linked(path) => {
                if !path.metadata()?.is_file() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Linked media must be a regular file.",
                    ));
                }
                let mut source = fs::File::open(path)?;
                if !source.metadata()?.is_file() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Linked media must be a regular file.",
                    ));
                }
                crate::writing::write_output_with(destination, |output| {
                    io::copy(&mut source, output).map(|_| ())
                })
            }
        }
    }
}

impl<'a> DocxExportPlan<'a> {
    pub fn new(
        project: &'a Project,
        selection: &[Uuid],
        options: DocxExportOptions,
    ) -> io::Result<Self> {
        let selected: HashSet<_> = selection.iter().copied().collect();
        let mut roots = Vec::new();
        collect_roots(&project.items, &selected, options, &mut roots);
        let [first, ..] = roots.as_slice() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Select at least one Binder item with exportable content.",
            ));
        };
        let single_file = selected.len() == 1
            && roots.len() == 1
            && first.item.kind == Kind::Text
            && first.children.is_empty()
            && usize::from(first.body) + first.media.len() == 1
            && !has_sidecars(first.item, options);
        let suggested_name = if single_file {
            let base = numbered_name(first.item, options, 1);
            if first.body {
                docx_name(&base)
            } else {
                media_name(&base, first.media[0].name(), false)
            }
        } else if selected.len() == 1 {
            safe_name(&first.item.title)
        } else {
            safe_name(&project.title)
        };
        Ok(Self {
            project,
            roots,
            options,
            suggested_name,
            single_file,
        })
    }

    pub fn is_single_file(&self) -> bool {
        self.single_file
    }

    pub fn suggested_name(&self) -> &str {
        &self.suggested_name
    }

    pub fn write(&self, destination: &Path) -> io::Result<()> {
        if self.single_file {
            let first = &self.roots[0];
            return if first.body {
                self.write_document(first.item, destination)
            } else {
                first.media[0].write(destination)
            };
        }
        super::export_directory::publish(destination, |staging| {
            self.write_level(&self.roots, staging)
        })
    }

    fn write_level(&self, nodes: &[ExportNode<'_>], directory: &Path) -> io::Result<()> {
        let mut names = HashSet::new();
        for (index, node) in nodes.iter().enumerate() {
            let base = numbered_name(node.item, self.options, index + 1);
            if node.body {
                let path = available_path(directory, &docx_name(&base), &mut names, true)?;
                self.write_document(node.item, &path)?;
            }
            for media in &node.media {
                let name = media_name(&base, media.name(), node.media.len() > 1);
                let path = available_path(directory, &name, &mut names, true)?;
                media.write(&path).map_err(|error| {
                    io::Error::new(
                        error.kind(),
                        format!("Could not export media {:?}. {error}", media.name()),
                    )
                })?;
            }
            self.write_sidecars(node.item, &base, directory, &mut names)?;
            if !node.children.is_empty() {
                let path = available_path(directory, &base, &mut names, false)?;
                fs::create_dir(&path)?;
                self.write_level(&node.children, &path)?;
            }
        }
        Ok(())
    }

    fn write_sidecars(
        &self,
        item: &Item,
        base: &str,
        directory: &Path,
        names: &mut HashSet<String>,
    ) -> io::Result<()> {
        if item.binder_separator {
            return Ok(());
        }
        if self.options.include_notes
            && let Some(notes) = docx_sidecars::notes_document(item)
        {
            let path = available_path(directory, &format!("{base} Notes.docx"), names, true)?;
            self.write_document(&notes, &path)?;
        }
        if self.options.include_metadata {
            let path = available_path(directory, &format!("{base} MetaData.txt"), names, true)?;
            crate::writing::write_output(
                docx_sidecars::metadata_text(self.project, item).as_bytes(),
                &path,
            )?;
        }
        if self.options.include_snapshots && !item.text_snapshots.is_empty() {
            let path = available_path(directory, &format!("{base} Snapshots"), names, false)?;
            fs::create_dir(&path)?;
            let mut snapshot_names = HashSet::new();
            for snapshot in &item.text_snapshots {
                let name = docx_name(&safe_name(&docx_sidecars::snapshot_name(snapshot)));
                let target = available_path(&path, &name, &mut snapshot_names, true)?;
                self.write_document(&docx_sidecars::snapshot_document(item, snapshot), &target)?;
            }
        }
        Ok(())
    }

    fn write_document(&self, item: &Item, path: &Path) -> io::Result<()> {
        crate::compile::export_individual_docx(
            Some(self.project),
            item,
            self.options.remove_comments_and_annotations,
            path,
        )
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Could not export {:?}. {error}", item.title),
            )
        })
    }
}

fn collect_roots<'a>(
    items: &'a [Item],
    selected: &HashSet<Uuid>,
    options: DocxExportOptions,
    result: &mut Vec<ExportNode<'a>>,
) {
    for item in items {
        if selected.contains(&item.id) {
            result.extend(ExportNode::from_item(item, options));
            if options.include_subdocuments {
                continue;
            }
        }
        collect_roots(&item.children, selected, options, result);
    }
}

impl<'a> ExportNode<'a> {
    fn from_item(item: &'a Item, options: DocxExportOptions) -> Option<Self> {
        let children = if options.include_subdocuments {
            item.children
                .iter()
                .filter_map(|child| Self::from_item(child, options))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let mut media = Vec::new();
        if !item.binder_separator {
            media.extend(item.linked_media().map(Media::Linked));
            media.extend(
                item.attachments
                    .iter()
                    .filter(|attachment| {
                        // Imported RTF is the source of the editable body, not a second media file.
                        !Path::new(&attachment.name)
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("rtf"))
                    })
                    .map(Media::Embedded),
            );
        }
        let body = !item.binder_separator
            && (!item.text.is_empty() || (item.kind == Kind::Text && media.is_empty()));
        (body || !media.is_empty() || !children.is_empty() || has_sidecars(item, options))
            .then_some(Self {
                item,
                body,
                media,
                children,
            })
    }
}

fn has_sidecars(item: &Item, options: DocxExportOptions) -> bool {
    !item.binder_separator
        && (options.include_metadata
            || (options.include_notes
                && item.notes.as_deref().is_some_and(|notes| !notes.is_empty()))
            || (options.include_snapshots && !item.text_snapshots.is_empty()))
}

fn numbered_name(item: &Item, options: DocxExportOptions, number: usize) -> String {
    let base = safe_name(&item.title);
    if options.number_files {
        format!("{number} {base}")
    } else {
        base
    }
}

fn docx_name(base: &str) -> String {
    with_suffix(base, "docx")
}

fn media_name(base: &str, original: &str, multiple: bool) -> String {
    let original = Path::new(original);
    let stem = if multiple {
        let source_stem = original
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("Media");
        safe_name(&format!("{base} - {source_stem}"))
    } else {
        safe_name(base)
    };
    match original.extension().and_then(|ext| ext.to_str()) {
        Some(ext) if ext.len() <= 48 => with_suffix(&stem, &safe_name(ext)),
        _ => stem,
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use super::*;

    #[test]
    fn preserves_binder_order_hierarchy_and_explicit_selection() -> io::Result<()> {
        let mut parent = Item::new("Scene", Kind::Text);
        parent.children.push(Item::new("Nested", Kind::Text));
        let nested = parent.children[0].id;
        let parent_id = parent.id;
        let mut folder = Item::new("Chapter", Kind::Folder);
        folder.text = "Folder body".into();
        folder.children.push(parent);
        let folder_id = folder.id;
        let sibling = Item::new("Sibling", Kind::Text);
        let sibling_id = sibling.id;
        let mut project = Project::new("Book");
        project.items[0].children = vec![folder, sibling];

        let selection = [sibling_id, nested, folder_id];
        let options = DocxExportOptions {
            number_files: true,
            ..Default::default()
        };
        let plan = DocxExportPlan::new(&project, &selection, options)?;
        assert!(!plan.is_single_file());
        assert_eq!(plan.suggested_name(), "Book");
        let destination =
            std::env::temp_dir().join(format!("scribbler-docx-batch-{}", Uuid::new_v4()));
        plan.write(&destination)?;
        for file in [
            "1 Chapter.docx",
            "1 Chapter/1 Scene.docx",
            "1 Chapter/1 Scene/1 Nested.docx",
            "2 Sibling.docx",
        ] {
            assert!(destination.join(file).is_file(), "{file}");
        }
        assert_eq!(fs::read_dir(&destination)?.count(), 3);
        let explicit = DocxExportPlan::new(
            &project,
            &selection,
            DocxExportOptions {
                include_subdocuments: false,
                ..options
            },
        )?;
        assert_eq!(
            explicit
                .roots
                .iter()
                .map(|node| node.item.id)
                .collect::<Vec<_>>(),
            [folder_id, nested, sibling_id]
        );
        assert!(explicit.roots.iter().all(|node| node.children.is_empty()));
        let single = DocxExportPlan::new(
            &project,
            &[parent_id],
            DocxExportOptions {
                include_subdocuments: false,
                ..Default::default()
            },
        )?;
        assert!(single.is_single_file());
        assert_eq!(single.suggested_name(), "Scene.docx");
        fs::remove_dir_all(destination)?;
        Ok(())
    }

    #[test]
    fn disambiguates_sanitized_names_without_overwriting() -> io::Result<()> {
        let mut project = Project::new("Book");
        project.items[0].children = vec![
            Item::new("../chapter", Kind::Text),
            Item::new("_CHAPTER.docx", Kind::Text),
        ];
        let selection = project.items[0]
            .children
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>();
        let plan = DocxExportPlan::new(&project, &selection, DocxExportOptions::default())?;
        let destination =
            std::env::temp_dir().join(format!("scribbler-docx-collisions-{}", Uuid::new_v4()));
        plan.write(&destination)?;
        assert!(destination.join("_chapter.docx").is_file());
        assert!(destination.join("_CHAPTER (2).docx").is_file());
        assert!(plan.write(&destination).is_err());
        assert_eq!(fs::read_dir(&destination)?.count(), 2);
        fs::remove_dir_all(destination)?;
        Ok(())
    }

    #[test]
    fn missing_later_image_does_not_publish_an_earlier_document() -> io::Result<()> {
        use crate::rich_text::{ImageSource, RichText};

        let fresh = std::env::temp_dir().join(format!("scribbler-docx-failed-{}", Uuid::new_v4()));
        let mut bad = Item::new("Missing image", Kind::Text);
        let mut rich = RichText::default();
        rich.insert_image(
            &mut bad.text,
            0,
            "Unavailable".into(),
            ImageSource::Linked(fresh.with_extension("png")),
        )
        .unwrap();
        bad.rich_text = Some(rich);
        let mut project = Project::new("Book");
        let good = Item::new("First", Kind::Text);
        let selected = [good.id, bad.id];
        project.items[0].children = vec![good, bad];
        let plan = DocxExportPlan::new(&project, &selected, DocxExportOptions::default())?;
        let failure = plan.write(&fresh).unwrap_err();
        assert!(failure.to_string().contains("Missing image"));
        assert!(!fresh.exists());
        Ok(())
    }

    #[test]
    fn one_document_with_sidecars_keeps_notes_metadata_snapshots_and_body_distinct()
    -> io::Result<()> {
        let mut project = Project::new("Book");
        let item = &mut project.items[0].children[0];
        item.title = "Scene".into();
        item.text = "Old draft".into();
        item.text_snapshots.push(item.snapshot("Earlier"));
        let snapshot_name = docx_sidecars::snapshot_name(&item.text_snapshots[0]);
        assert!(snapshot_name.starts_with("Earlier - "));
        let snapshot_path = format!(
            "1 Scene Snapshots/{}",
            docx_name(&safe_name(&snapshot_name))
        );
        item.text = "New draft".into();
        item.notes = Some("Inspector notes".into());
        item.label = Some("Research".into());
        item.synopsis = Some("Summary".into());
        item.created_at = Some(crate::project::ItemTimestamp::Imported(
            "2024-03-02 10:11:12 +0200".into(),
        ));
        item.modified_at = Some(crate::project::ItemTimestamp::Imported(
            "2024-03-03 12:13:14 -0700".into(),
        ));
        let selected = [item.id];
        let default_plan = DocxExportPlan::new(&project, &selected, DocxExportOptions::default())?;
        assert!(default_plan.is_single_file());
        let plan = DocxExportPlan::new(
            &project,
            &selected,
            DocxExportOptions {
                number_files: true,
                include_notes: true,
                include_metadata: true,
                include_snapshots: true,
                ..Default::default()
            },
        )?;
        assert!(!plan.is_single_file());
        let destination =
            std::env::temp_dir().join(format!("scribbler-sidecars-{}", Uuid::new_v4()));
        plan.write(&destination)?;
        for (path, text) in [
            ("1 Scene.docx", "New draft"),
            ("1 Scene Notes.docx", "Inspector notes"),
            (snapshot_path.as_str(), "Old draft"),
        ] {
            let output = std::process::Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(destination.join(path))
                .arg("word/document.xml")
                .output()?;
            assert!(output.status.success(), "{path}");
            assert!(String::from_utf8_lossy(&output.stdout).contains(text));
        }
        let metadata = fs::read_to_string(destination.join("1 Scene MetaData.txt"))?;
        assert!(metadata.contains("Created: 2024-03-02 10:11:12 +0200"));
        assert!(metadata.contains("Modified: 2024-03-03 12:13:14 -0700"));
        assert!(metadata.contains("Label: Research"));
        assert!(metadata.contains("Synopsis:\nSummary"));
        fs::remove_dir_all(destination)
    }

    #[test]
    fn media_exports_original_bytes_for_single_and_nested_selections() -> io::Result<()> {
        let mut project = Project::new("Book");
        let mut embedded = Item::new("Image", Kind::Text);
        embedded.attachments.push(Attachment {
            name: "../../original.png".into(),
            data_base64: "AAECAw==".into(),
        });
        let folder = std::env::temp_dir().join(format!("scribbler-media-{}", Uuid::new_v4()));
        let original = folder.with_extension("pdf");
        fs::write(&original, b"Original linked bytes")?;
        let mut linked = Item::new("Reference", Kind::Text);
        linked.external_media = Some(original.clone());
        let selected = [linked.id, embedded.id];
        project.items[0].children = vec![embedded, linked];
        let single = DocxExportPlan::new(&project, &selected[..1], DocxExportOptions::default())?;
        assert!(single.is_single_file());
        assert_eq!(single.suggested_name(), "Reference.pdf");
        let single_destination = folder.with_extension("existing.pdf");
        fs::write(&single_destination, b"Old bytes")?;
        single.write(&single_destination)?;
        assert_eq!(fs::read(&single_destination)?, b"Original linked bytes");

        let batch = DocxExportPlan::new(&project, &selected, DocxExportOptions::default())?;
        batch.write(&folder)?;
        assert_eq!(fs::read(folder.join("Image.png"))?, [0, 1, 2, 3]);
        assert_eq!(
            fs::read(folder.join("Reference.pdf"))?,
            b"Original linked bytes"
        );
        assert_eq!(fs::read_dir(&folder)?.count(), 2);
        fs::remove_dir_all(folder)?;
        fs::remove_file(original)?;
        fs::remove_file(single_destination)
    }
}
