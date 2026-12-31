use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use scribbler::project::{Item, Kind};

const RTF: &[u8] = br"{\rtf1\ansi Known text}";
const WEBARCHIVE: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>WebMainResource</key><dict>
<key>WebResourceURL</key><string>https://example.invalid/</string>
<key>WebResourceMIMEType</key><string>text/html</string>
<key>WebResourceData</key><data>PHRpdGxlPkVtYmVkZGVkIHRpdGxlPC90aXRsZT4=</data>
</dict></dict></plist>"#;

struct Fixture {
    directory: PreparationDirectory,
    package: PathBuf,
    manifest: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile();
        let package = directory.0.join("Source.scriv");
        fs::create_dir_all(package.join("Files/Data")).unwrap();
        let manifest = package.join("Source.scrivx");
        fs::write(&manifest, "<ScrivenerProject Version=\"2.0\"><Binder>").unwrap();
        Self {
            directory,
            package,
            manifest,
        }
    }

    fn payload(&self, id: Uuid, extension: &str) -> PathBuf {
        let directory = self.package.join("Files/Data").join(id.to_string());
        fs::create_dir_all(&directory).unwrap();
        directory.join(format!("content.{extension}"))
    }

    fn index(&self, entries: &[(Uuid, &str)]) {
        let entries: String = entries
            .iter()
            .map(|(id, title)| format!("<Document ID=\"{id}\"><Title>{title}</Title></Document>"))
            .collect();
        fs::write(
            self.package.join("Files/search.indexes"),
            format!("<SearchIndexes>{entries}</SearchIndexes>"),
        )
        .unwrap();
    }

    fn recover(&self, path: &Path) -> Workspace {
        let mut workspace = Workspace::blank();
        accept_recovery(&mut workspace, path);
        workspace
    }

    fn reopen(&self, project: &Project) -> Project {
        let path = self.directory.0.join("Destination.scbr");
        project.write(&path).unwrap();
        Project::read(path).unwrap()
    }
}

fn accept_recovery(workspace: &mut Workspace, path: &Path) {
    workspace.finish_project_import(Some(path));
    let Some(ProjectImport::FlatRecovery(recovery)) = workspace.project_import.take() else {
        panic!("Expected flat recovery prompt. {:?}", workspace.problem);
    };
    workspace.apply_flat_recovery(*recovery);
}

fn tempfile() -> PreparationDirectory {
    let path = std::env::temp_dir().join(format!("scribbler-flat-recovery-test-{}", Uuid::new_v4()));
    fs::create_dir(&path).unwrap();
    PreparationDirectory(path)
}

fn payload(item: &Item) -> Vec<u8> {
    assert_eq!(item.attachments.len(), 1);
    STANDARD.decode(&item.attachments[0].data_base64).unwrap()
}

#[test]
fn project_flat_recovery_a01_warning_cancellation_and_flat_copy() {
    let source = Fixture::new();
    let ids = [Uuid::from_u128(1), Uuid::from_u128(2)];
    let files = [
        source.payload(ids[0], "rtf"),
        source.payload(ids[1], "webarchive"),
    ];
    for (path, bytes) in files.iter().zip([RTF, WEBARCHIVE]) {
        fs::write(path, bytes).unwrap();
    }
    let manifest_bytes = fs::read(&source.manifest).unwrap();
    let mut workspace = Workspace::blank();
    workspace.project.items[1]
        .children
        .push(Item::new("Selected research", Kind::Text));
    workspace.selected = Some(workspace.project.items[1].children[0].id);
    let selected = workspace.selected;
    let before = workspace.project.clone();
    workspace.finish_project_import(Some(&source.package));
    assert!(matches!(
        workspace.project_import,
        Some(ProjectImport::FlatRecovery(_))
    ));
    assert_eq!(workspace.project, before);
    assert!(!workspace.dirty());
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        workspace.project_import_dialog(ui.ctx());
    });
    let output = ctx.run_ui(Default::default(), |ui| {
        workspace.project_import_dialog(ui.ctx());
    });
    for label in ["Recover Project?", RECOVERY_WARNING, "Cancel", "OK"] {
        assert!(
            output.shapes.iter().any(|shape| matches!(
                &shape.shape, egui::Shape::Text(text) if text.galley.text() == label
            )),
            "missing {label}"
        );
    }
    let _ = ctx.run_ui(
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ui| workspace.project_import_dialog(ui.ctx()),
    );
    assert!(workspace.project_import.is_none());
    assert_eq!(workspace.project, before);
    assert_eq!(workspace.selected, selected);
    assert!(!workspace.dirty());
    assert!(workspace.problem.is_none());
    assert_eq!(fs::read(&source.manifest).unwrap(), manifest_bytes);
    for (path, bytes) in files.iter().zip([RTF, WEBARCHIVE]) {
        assert_eq!(fs::read(path).unwrap(), bytes);
    }

    accept_recovery(&mut workspace, &source.package);
    assert_eq!(workspace.selected, selected);
    assert!(workspace.dirty());
    assert!(workspace.problem.is_none());
    let reopened = source.reopen(&workspace.project);
    assert_eq!(reopened.items.len(), before.items.len() + 1);
    assert_eq!(reopened.items[..before.items.len()], before.items);
    let group = reopened.items.last().unwrap();
    assert_eq!(
        (group.title.as_str(), group.kind),
        ("Source (Recovered)", Kind::Folder)
    );
    assert_eq!(group.children.len(), 2);
    for ((item, path), bytes) in group.children.iter().zip(files).zip([RTF, WEBARCHIVE]) {
        assert!(item.children.is_empty());
        assert!(item.created_at.is_some());
        assert!(item.external_media.is_none());
        assert!(!ids.contains(&item.id));
        assert_eq!(payload(item), bytes);
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
    assert_eq!(fs::read(&source.manifest).unwrap(), manifest_bytes);
}

#[test]
fn project_flat_recovery_a02_index_titles_and_repeated_payloads() {
    let ids = [Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3)];
    let first_name = "Index-only title";
    let second_name = "Changed index title";
    let recover = |title| {
        let fixture = Fixture::new();
        fixture.index(&[(ids[0], "Repeated"), (ids[1], "Repeated"), (ids[2], title)]);
        for (id, bytes) in ids
            .into_iter()
            .zip([b"".as_slice(), b"", b"Distinct content"])
        {
            fs::write(fixture.payload(id, "txt"), bytes).unwrap();
        }
        fixture
            .recover(&fixture.manifest)
            .project
            .items
            .pop()
            .unwrap()
            .children
    };
    let first = recover(first_name);
    let second = recover(second_name);
    for (items, title) in [(&first, first_name), (&second, second_name)] {
        assert_eq!(
            items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(),
            [title, "Repeated", "Repeated"]
        );
        assert_eq!(
            items.iter().map(payload).collect::<Vec<_>>(),
            [b"Distinct content".to_vec(), b"".to_vec(), b"".to_vec()]
        );
        assert_ne!(items[1].id, items[2].id);
    }
}

#[test]
fn project_flat_recovery_a03_missing_index_and_missing_binder() {
    for manifest in [
        Some("<ScrivenerProject Version=\"2.0\"><Binder>"),
        Some("<ScrivenerProject Version=\"2.0\"/>"),
        None,
    ] {
        let fixture = Fixture::new();
        if let Some(xml) = manifest {
            fs::write(&fixture.manifest, xml).unwrap();
        } else {
            fs::remove_file(&fixture.manifest).unwrap();
        }
        for (id, extension, bytes) in [(1, "rtf", RTF), (2, "webarchive", WEBARCHIVE)] {
            fs::write(fixture.payload(Uuid::from_u128(id), extension), bytes).unwrap();
        }
        let workspace = fixture.recover(&fixture.package);
        let reopened = fixture.reopen(&workspace.project);
        let items = &reopened.items.last().unwrap().children;
        assert_eq!(items.len(), 2);
        for (item, bytes) in items.iter().zip([RTF, WEBARCHIVE]) {
            assert!(item.title.is_empty());
            assert_eq!(payload(item), bytes);
        }
        assert!(!fixture.package.join("Files/search.indexes").exists());
        assert_eq!(
            fs::read_to_string(&fixture.manifest).ok().as_deref(),
            manifest
        );
    }
}

#[test]
fn project_flat_recovery_a04_collision_and_unavailable_payload() {
    let fixture = Fixture::new();
    let readable = fixture.payload(Uuid::from_u128(1), "txt");
    let unavailable = fixture.payload(Uuid::from_u128(2), "txt");
    fs::write(&readable, "Text").unwrap();
    fs::create_dir(&unavailable).unwrap();

    let mut workspace = Workspace::blank();
    let mut existing = Item::new("Source (Recovered)", Kind::Folder);
    existing.children.push(Item::new("Keep", Kind::Text));
    workspace.project.items.push(existing.clone());
    accept_recovery(&mut workspace, &fixture.package);
    let diagnostic = workspace.problem.as_deref().unwrap();
    assert!(diagnostic.contains("Recovery completed with omissions."));
    assert!(diagnostic.contains("content.txt: A project payload is not a regular file."));
    assert_eq!(
        workspace.status,
        "Recovered 1 item into Source (Recovered)."
    );

    let reopened = fixture.reopen(&workspace.project);
    let groups = reopened
        .items
        .iter()
        .filter(|item| item.title == existing.title)
        .collect::<Vec<_>>();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0], &existing);
    assert_ne!(groups[1].id, existing.id);
    assert_eq!(groups[1].children.len(), 1);
    assert_eq!(payload(&groups[1].children[0]), b"Text");
    assert_eq!(fs::read(readable).unwrap(), b"Text");
    assert!(unavailable.is_dir());
}

fn one_page_pdf() -> Vec<u8> {
    use std::fmt::Write as _;

    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 72 72] /Resources << >> /Contents 4 0 R >>",
        "<< /Length 0 >>\nstream\nendstream",
    ];
    let mut pdf = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        writeln!(pdf, "{} 0 obj\n{object}\nendobj", index + 1).unwrap();
    }
    let xref = pdf.len();
    pdf.push_str("xref\n0 5\n0000000000 65535 f \n");
    for offset in offsets {
        writeln!(pdf, "{offset:010} 00000 n ").unwrap();
    }
    writeln!(
        pdf,
        "trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF"
    )
    .unwrap();
    pdf.into_bytes()
}

#[test]
fn project_flat_recovery_a05_image_pdf_text_and_ordinary_file() {
    use scribbler::{print::ResearchPrintJob, project::ResearchMediaKind};

    let fixture = Fixture::new();
    let ids = [1, 2, 3, 4].map(Uuid::from_u128);
    let titles = [
        "Image control",
        "PDF control",
        "Text control",
        "Other control",
    ];
    let extensions = ["png", "pdf", "rtf", "opaque"];
    fixture.index(&std::array::from_fn::<_, 4, _>(|index| {
        (ids[index], titles[index])
    }));
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
        3,
        2,
        image::Rgba([35, 128, 64, 255]),
    ))
    .write_to(&mut png, image::ImageFormat::Png)
    .unwrap();
    let png = png.into_inner();
    let pdf = one_page_pdf();
    let contents = [png.as_slice(), pdf.as_slice(), RTF, b"\x00\xffopaque\x00"];
    let paths =
        std::array::from_fn::<_, 4, _>(|index| fixture.payload(ids[index], extensions[index]));
    for (path, bytes) in paths.iter().zip(contents) {
        fs::write(path, bytes).unwrap();
    }

    let workspace = fixture.recover(&fixture.package);
    assert!(workspace.problem.is_none(), "{:?}", workspace.problem);
    let reopened = fixture.reopen(&workspace.project);
    let items = &reopened.items.last().unwrap().children;
    assert_eq!(items.len(), 4);
    for index in 0..4 {
        let item = items
            .iter()
            .find(|item| item.title == titles[index])
            .unwrap();
        assert!(!ids.contains(&item.id));
        assert_eq!(
            item.attachments[0].name,
            format!("content.{}", extensions[index])
        );
        assert_eq!(payload(item), contents[index]);
        assert_eq!(fs::read(&paths[index]).unwrap(), contents[index]);
    }

    let item = |index: usize| {
        items
            .iter()
            .find(|item| item.title == titles[index])
            .unwrap()
    };
    assert_eq!(
        item(0).replaceable_media_kind(),
        Some(ResearchMediaKind::Image)
    );
    assert_eq!(
        item(1).replaceable_media_kind(),
        Some(ResearchMediaKind::Pdf)
    );
    assert_eq!(item(2).text, "Known text");
    assert_eq!(item(3).replaceable_media_kind(), None);
    assert!(item(3).text.is_empty());

    let ctx = egui::Context::default();
    let mut viewer = crate::media_view::MediaViewer::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        assert!(viewer.draw(ui, item(0), false))
    });
    assert!(
        matches!(viewer.print_job(item(0), false), Some(ResearchPrintJob::Image(bytes)) if bytes == png)
    );

    #[cfg(target_os = "macos")]
    {
        let _ = ctx.run_ui(Default::default(), |ui| {
            assert!(viewer.draw(ui, item(1), false))
        });
        assert!(
            matches!(viewer.print_job(item(1), false), Some(ResearchPrintJob::Pdf { bytes, .. }) if bytes == pdf)
        );
        let other = ctx.run_ui(Default::default(), |ui| {
            assert!(viewer.draw(ui, item(3), false))
        });
        assert!(other.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "This research file has no built-in preview.")
        }));
    }
}

#[test]
fn project_flat_recovery_first_available_main_payload() {
    let fixture = Fixture::new();
    let id = Uuid::from_u128(1);
    fs::create_dir(fixture.payload(id, "aaa")).unwrap();
    fs::write(fixture.payload(id, "comments"), b"auxiliary comments").unwrap();
    fs::write(fixture.payload(id, "styles"), b"auxiliary styles").unwrap();
    fs::write(fixture.payload(id, "txt"), b"available main payload").unwrap();
    fs::write(fixture.payload(id, "zzz"), b"second available main payload").unwrap();

    let workspace = fixture.recover(&fixture.package);
    assert!(
        workspace
            .problem
            .as_deref()
            .unwrap()
            .contains("content.aaa")
    );
    let reopened = fixture.reopen(&workspace.project);
    let group = reopened.items.last().unwrap();
    assert_eq!(group.children.len(), 1);
    let item = &group.children[0];
    assert_eq!(item.text, "available main payload");
    assert_eq!(
        inventory(item),
        [
            ("content.txt", b"available main payload".as_slice()),
            ("content.comments", b"auxiliary comments".as_slice()),
            ("content.styles", b"auxiliary styles".as_slice()),
            ("content.zzz", b"second available main payload".as_slice()),
        ]
        .into_iter()
        .map(|(name, bytes)| (name, bytes.to_vec()))
        .collect(),
    );
}

fn inventory(item: &Item) -> std::collections::BTreeMap<&str, Vec<u8>> {
    item.attachments
        .iter()
        .map(|attachment| {
            (
                attachment.name.as_str(),
                STANDARD.decode(&attachment.data_base64).unwrap(),
            )
        })
        .collect()
}

#[test]
fn project_flat_recovery_a06_recovers_mixed_case_stems_and_extensions() {
    use scribbler::project::ResearchMediaKind;

    let pdf = one_page_pdf();
    let cases = [
        (Uuid::from_u128(1), "Control", "content.rtf", RTF),
        (Uuid::from_u128(2), "Mixed stem", "CoNtEnT.rtf", RTF),
        (
            Uuid::from_u128(3),
            "Mixed extension",
            "content.PdF",
            pdf.as_slice(),
        ),
    ];
    for candidates in [&cases[..], &cases[1..2]] {
        let fixture = Fixture::new();
        fixture.index(
            &candidates
                .iter()
                .map(|&(id, title, _, _)| (id, title))
                .collect::<Vec<_>>(),
        );
        let paths = candidates
            .iter()
            .map(|&(id, _, filename, bytes)| {
                let path = fixture.payload(id, "rtf").with_file_name(filename);
                fs::write(&path, bytes).unwrap();
                path
            })
            .collect::<Vec<_>>();
        let workspace = fixture.recover(&fixture.package);
        assert!(workspace.problem.is_none(), "{:?}", workspace.problem);
        let reopened = fixture.reopen(&workspace.project);
        let items = &reopened.items.last().unwrap().children;
        assert_eq!(items.len(), candidates.len());
        for (&(id, title, filename, bytes), path) in candidates.iter().zip(paths) {
            let item = items.iter().find(|item| item.title == title).unwrap();
            assert_ne!(item.id, id);
            assert_eq!(item.attachments[0].name, filename);
            assert_eq!(payload(item), bytes);
            assert_eq!(fs::read(path).unwrap(), bytes);
            if bytes == pdf {
                assert_eq!(item.replaceable_media_kind(), Some(ResearchMediaKind::Pdf));
            } else {
                assert_eq!(item.text, "Known text");
            }
        }
    }
}

#[test]
fn project_flat_recovery_a07_preserves_companions_and_secondary_main() {
    use scribbler::project::ResearchMediaKind;

    let fixture = Fixture::new();
    let ids = [1, 2].map(Uuid::from_u128);
    let pdf = one_page_pdf();
    let companions = [
        ("content.rtf", RTF),
        ("notes.rtf", br"{\rtf1\ansi Known notes}".as_slice()),
        ("content.comments", b"Comment payload"),
        ("content.styles", b"Styles payload"),
    ];
    let two_main = [("content.pdf", pdf.as_slice()), ("content.rtf", RTF)];
    let cases = [
        (ids[0], "Body with companions", companions.as_slice()),
        (ids[1], "Two main files", two_main.as_slice()),
    ];
    fixture.index(&[(ids[0], cases[0].1), (ids[1], cases[1].1)]);
    for &(id, _, files) in &cases {
        for &(name, bytes) in files {
            fs::write(fixture.payload(id, "rtf").with_file_name(name), bytes).unwrap();
        }
    }
    let workspace = fixture.recover(&fixture.package);
    assert!(workspace.problem.is_none(), "{:?}", workspace.problem);
    let reopened = fixture.reopen(&workspace.project);
    let items = &reopened.items.last().unwrap().children;
    assert_eq!(items.len(), cases.len());
    for &(id, title, files) in &cases {
        let item = items.iter().find(|item| item.title == title).unwrap();
        assert_ne!(item.id, id);
        assert_eq!(
            inventory(item),
            files
                .iter()
                .map(|&(name, bytes)| (name, bytes.to_vec()))
                .collect()
        );
        assert_eq!(item.attachments[0].name, files[0].0);
        for &(name, bytes) in files {
            assert_eq!(
                fs::read(fixture.payload(id, "rtf").with_file_name(name)).unwrap(),
                bytes
            );
        }
    }
    assert_eq!(items[0].text, "Known text");
    assert_eq!(
        items[1].replaceable_media_kind(),
        Some(ResearchMediaKind::Pdf)
    );
}

#[test]
fn project_flat_recovery_a08_reports_an_unavailable_companion_and_retries() {
    let fixture = Fixture::new();
    let ids = [1, 2].map(Uuid::from_u128);
    fixture.index(&[(ids[0], "Control"), (ids[1], "With notes")]);
    let control = fixture.payload(ids[0], "rtf");
    let body = fixture.payload(ids[1], "rtf");
    let notes = body.with_file_name("notes.rtf");
    fs::write(&control, RTF).unwrap();
    fs::write(&body, RTF).unwrap();
    fs::create_dir(&notes).unwrap();

    let mut workspace = Workspace::blank();
    let destination = fixture.directory.0.join("Destination.scbr");
    let unrelated = Item::new("Unrelated destination text", Kind::Text);
    let unrelated_id = unrelated.id;
    workspace.project.items[0].children.push(unrelated.clone());
    workspace.project.write_new(&destination).unwrap();
    workspace.load(Project::read(&destination).unwrap(), destination.clone());
    accept_recovery(&mut workspace, &fixture.package);
    let problem = workspace.problem.as_ref().unwrap();
    assert!(problem.contains("Recovery completed with omissions."));
    assert!(problem.contains("notes.rtf: A project payload is not a regular file."));

    let retained = fixture
        .directory
        .0
        .join("Destination before import.scbr");
    fs::rename(&destination, &retained).unwrap();
    assert!(!workspace.save(false));
    assert!(workspace.dirty());
    assert_eq!(workspace.project.items.last().unwrap().children.len(), 2);
    assert_eq!(
        Project::read(&retained).unwrap().get(unrelated_id),
        Some(&unrelated)
    );
    fs::rename(retained, &destination).unwrap();
    assert!(workspace.save(false));
    let saved = Project::read(&destination).unwrap();
    assert_eq!(saved.get(unrelated_id), Some(&unrelated));
    for item in &saved.items.last().unwrap().children {
        assert_eq!(payload(item), RTF);
    }
    assert_eq!(fs::read(&control).unwrap(), RTF);
    assert_eq!(fs::read(&body).unwrap(), RTF);
    assert!(notes.is_dir());

    fs::remove_dir(&notes).unwrap();
    let restored_notes = br"{\rtf1\ansi Restored notes}";
    fs::write(&notes, restored_notes).unwrap();
    let retried = fixture.recover(&fixture.package);
    assert!(retried.problem.is_none(), "{:?}", retried.problem);
    let reopened = fixture.reopen(&retried.project);
    let recovered = reopened
        .items
        .last()
        .unwrap()
        .children
        .iter()
        .find(|item| item.title == "With notes")
        .unwrap();
    assert_eq!(
        inventory(recovered).get("notes.rtf").unwrap(),
        restored_notes
    );
    assert_eq!(fs::read(notes).unwrap(), restored_notes);
}
