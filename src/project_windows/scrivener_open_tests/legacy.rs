use super::*;
use scribbler::{organization::ReferenceTarget, project::ResearchMediaKind};
use std::collections::BTreeMap;

const ARCHIVE: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>WebMainResource</key><dict>
<key>WebResourceData</key><data>PHA+UmVzZWFyY2g8L3A+</data>
<key>WebResourceURL</key><string>https://example.com/</string>
<key>WebResourceMIMEType</key><string>text/html</string>
</dict></dict></plist>"#;
const SNAPSHOT_DATE_UNIX: u64 = 1_797_090_029;

struct LegacyFixture {
    directory: PathBuf,
    package: PathBuf,
    manifest: PathBuf,
    first_body: PathBuf,
    ids: [Uuid; 8],
}

impl LegacyFixture {
    fn new(ids: [Uuid; 8], numbers: [u64; 8], package_name: &str) -> Self {
        let directory = std::env::temp_dir().join(format!("scribbler-legacy-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let package = directory.join(package_name);
        let manifest = package.join("Legacy.scrivx");
        let docs = package.join("Files/Docs");
        fs::create_dir_all(&docs).unwrap();
        fs::write(package.join("Files/version.txt"), "18").unwrap();
        let [draft, research, trash, folder, first, second, empty, media] =
            std::array::from_fn::<_, 8, _>(|index| {
                format!(r#"UUID="{}" ID="{}""#, ids[index], numbers[index])
            });
        fs::write(
            &manifest,
            format!(
                r#"<ScrivenerProject Version="1.5"><Binder>
<BinderItem {draft} Type="DraftFolder"><Title>Draft</Title><Children>
<BinderItem {folder} Type="Folder"><Title>Chapter</Title><Children>
<BinderItem {first} Type="Text"><Title>Same Title</Title></BinderItem>
<BinderItem {second} Type="Text"><Title>Same Title</Title></BinderItem>
<BinderItem {empty} Type="Text"><Title>Empty</Title></BinderItem>
</Children></BinderItem></Children></BinderItem>
<BinderItem {research} Type="ResearchFolder"><Title>Research</Title><Children>
<BinderItem {media} Type="WebArchive"><Title>Research Page</Title></BinderItem>
</Children></BinderItem>
<BinderItem {trash} Type="TrashFolder"><Title>Trash</Title></BinderItem>
</Binder></ScrivenerProject>"#
            ),
        )
        .unwrap();
        let first_body = docs.join(format!("{}.rtf", numbers[4]));
        fs::write(&first_body, br"{\rtf1\ansi {\b First marker.}}").unwrap();
        fs::write(
            docs.join(format!("{}.rtf", numbers[5])),
            format!(
                r#"{{\rtf1\ansi {{\i Second marker.}} {{\field{{\*\fldinst HYPERLINK "scrivlnk://{}"}}{{\fldrslt First}}}} {{\field{{\*\fldinst HYPERLINK "scrivlnk://{}"}}{{\fldrslt Second}}}}}}"#,
                ids[4], ids[5],
            ),
        )
        .unwrap();
        fs::write(docs.join(format!("{}.webarchive", numbers[7])), ARCHIVE).unwrap();
        let snapshots = package.join(format!("Snapshots/{}.snapshots", numbers[5]));
        fs::create_dir_all(&snapshots).unwrap();
        fs::write(
            snapshots.join("index.xml"),
            "<Snapshots><Snapshot><Title>Earlier draft</Title><Date>2026-12-12 08:40:29 -0700</Date></Snapshot></Snapshots>",
        )
        .unwrap();
        fs::write(
            snapshots.join("2026-12-12-08-40-29-0700.rtf"),
            br"{\rtf1\ansi Earlier text.}",
        )
        .unwrap();
        Self {
            directory,
            package,
            manifest,
            first_body,
            ids,
        }
    }

    fn ordinary() -> Self {
        Self::new(
            std::array::from_fn(|_| Uuid::new_v4()),
            [1, 2, 3, 4, 5, 6, 7, 8],
            "Legacy.scriv",
        )
    }

    fn routes(&self) -> [&Path; 2] {
        [&self.package, &self.manifest]
    }

    fn hashes(&self) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
        fn visit(root: &Path, dir: &Path, files: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
            for member in fs::read_dir(dir).unwrap() {
                let path = member.unwrap().path();
                let relative = path.strip_prefix(root).unwrap().to_owned();
                if path.is_dir() {
                    files.insert(relative, None);
                    visit(root, &path, files);
                } else {
                    files.insert(
                        relative,
                        Some(Sha256::digest(fs::read(&path).unwrap()).to_vec()),
                    );
                }
            }
        }
        let mut files = BTreeMap::new();
        visit(&self.package, &self.package, &mut files);
        files
    }
}

impl Drop for LegacyFixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.directory).unwrap();
    }
}

fn startup_host() -> ProjectWindows {
    let mut root = Workspace::blank();
    root.startup = true;
    ProjectWindows::new(root)
}

fn open_from_picker(host: &mut ProjectWindows, path: &Path, ctx: &egui::Context) {
    assert!(crate::is_openable_project(path));
    host.root.choose_project_to_open(ctx, || Some(path.into()));
    let request = host.root.window.as_mut().unwrap().open.take().unwrap();
    host.open(ViewportId::ROOT, request, ctx);
}

const MANUAL: SaveMode = SaveMode::Manual { snapshots: false };

#[test]
fn llo_t01_legacy_routes_and_decimal_associations() {
    let first = LegacyFixture::ordinary();
    let second = LegacyFixture::new(first.ids, [51, 52, 53, 54, 31, 20, 5, 58], "Renamed.scriv");
    let ctx = egui::Context::default();
    for fixture in [&first, &second] {
        for path in fixture.routes() {
            let mut host = startup_host();
            open_from_picker(&mut host, path, &ctx);
            assert!(host.root.problem.is_none(), "{:?}", host.root.problem);
            let roots = &host.root.project.items;
            assert_eq!(
                roots.iter().map(|item| item.id).collect::<Vec<_>>(),
                fixture.ids[..3]
            );
            let chapter = &roots[0].children[0];
            assert_eq!(
                (chapter.id, chapter.title.as_str()),
                (fixture.ids[3], "Chapter")
            );
            assert_eq!(
                chapter
                    .children
                    .iter()
                    .map(|item| item.id)
                    .collect::<Vec<_>>(),
                fixture.ids[4..7]
            );
            let [first, second, empty] = chapter.children.as_slice() else {
                panic!("unexpected tree")
            };
            assert_eq!(first.title, second.title);
            assert_eq!(first.text, "First marker.");
            assert_eq!(second.text, "Second marker. First Second");
            assert!(
                first
                    .rich_text
                    .as_ref()
                    .unwrap()
                    .spans()
                    .iter()
                    .any(|span| span.format.bold)
            );
            assert!(
                second
                    .rich_text
                    .as_ref()
                    .unwrap()
                    .spans()
                    .iter()
                    .any(|span| span.format.italic)
            );
            assert!(empty.text.is_empty());
            assert!(empty.attachments.is_empty());
        }
    }
}

#[test]
fn llo_t02_legacy_media_snapshots_and_links_reopen() {
    let fixture = LegacyFixture::ordinary();
    let ctx = egui::Context::default();
    for (trial, path) in fixture.routes().into_iter().enumerate() {
        let mut host = startup_host();
        open_from_picker(&mut host, path, &ctx);
        assert!(host.root.problem.is_none(), "{:?}", host.root.problem);
        let destination = fixture
            .directory
            .join(format!("Converted-{trial}.scbr"));
        for step in [0, 1] {
            let media = host.root.project.get(fixture.ids[7]).unwrap();
            assert_eq!(
                media.replaceable_media_kind(),
                Some(ResearchMediaKind::WebArchive)
            );
            let archive = &media.attachments[0];
            let bytes = base64::Engine::decode(
                &base64::engine::general_purpose::STANDARD,
                &archive.data_base64,
            )
            .unwrap();
            assert_eq!(bytes, ARCHIVE);
            let text = host.root.project.get(fixture.ids[5]).unwrap();
            assert_eq!(text.text, "Second marker. First Second");
            let [snapshot] = text.text_snapshots.as_slice() else {
                panic!("expected one snapshot")
            };
            assert_eq!(snapshot.title, "Earlier draft");
            assert_eq!(snapshot.text, "Earlier text.");
            assert_eq!(snapshot.captured_at_unix, Some(SNAPSHOT_DATE_UNIX));
            let links = text.rich_text.as_ref().unwrap().links().to_vec();
            assert_eq!(links.len(), 2);
            for (link, id) in links.into_iter().zip(&fixture.ids[4..6]) {
                assert_eq!(link.target, ReferenceTarget::Item(*id));
                assert!(host.root.open_text_link(&ctx, fixture.ids[5], link, false));
                assert_eq!(host.root.selected, Some(*id));
            }
            if step == 0 {
                assert!(
                    host.root
                        .save_project_with_destination(false, MANUAL, |_| Some(
                            destination.clone()
                        ))
                );
                assert!(host.root.close_project(&ctx, ViewportId::ROOT));
                open(&mut host, &destination, &ctx);
            }
        }
    }
}

#[test]
fn llo_t03_legacy_save_cancellation_and_source_integrity() {
    let fixture = LegacyFixture::ordinary();
    let hashes = fixture.hashes();
    let native = fixture.directory.join("Native.scbr");
    Project::new("Native").write(&native).unwrap();
    let native_bytes = fs::read(&native).unwrap();
    let ctx = egui::Context::default();
    let mut root = Workspace::blank();
    root.open_project_at(native.clone());
    let pending = root.selected.unwrap();
    root.project.get_mut(pending).unwrap().text = "Other pending edit".into();
    root.edited();
    let mut host = ProjectWindows::new(root);
    open_from_picker(&mut host, &fixture.package, &ctx);
    let (viewport, imported) = &mut host.children[0];
    let id = fixture.ids[4];
    imported.project.get_mut(id).unwrap().text = "Legacy pending edit".into();
    imported.edited();
    assert!(!imported.save_project_with_destination(false, MANUAL, |_| None));
    assert!(imported.dirty());
    assert!(imported.path.is_none());
    assert_eq!(
        imported.project.get(id).unwrap().text,
        "Legacy pending edit"
    );
    let destination = fixture.directory.join("Copy.scbr");
    assert!(imported.save_project_with_destination(false, MANUAL, |_| Some(destination.clone())));
    assert!(imported.close_project(&ctx, *viewport));
    let mut reopened = startup_host();
    open(&mut reopened, &destination, &ctx);
    assert_eq!(
        reopened.root.project.get(id).unwrap().text,
        "Legacy pending edit"
    );
    assert!(reopened.root.project.get(fixture.ids[7]).is_some());
    assert!(host.root.dirty());
    assert_eq!(
        host.root.project.get(pending).unwrap().text,
        "Other pending edit"
    );
    assert_eq!(fs::read(&native).unwrap(), native_bytes);
    assert_eq!(fixture.hashes(), hashes);
}

#[test]
fn llo_t04_legacy_invalid_inputs_preserve_other_workspace() {
    let fixture = LegacyFixture::ordinary();
    let valid = fs::read_to_string(&fixture.manifest).unwrap();
    let ctx = egui::Context::default();
    let native = fixture.directory.join("Native.scbr");
    Project::new("Native").write(&native).unwrap();
    let native_bytes = fs::read(&native).unwrap();
    let mut root = Workspace::blank();
    root.open_project_at(native.clone());
    let pending = root.selected.unwrap();
    root.project.get_mut(pending).unwrap().text = "Pending".into();
    root.edited();
    let mut host = ProjectWindows::new(root);
    for (manifest, invalid_body, message) in [
        (
            "<ScrivenerProject Version=\"1.5\">".into(),
            false,
            "Invalid project XML",
        ),
        (
            valid.replace("ID=\"6\"", "ID=\"5\""),
            false,
            "Duplicate legacy item identifier 5",
        ),
        (valid, true, "Could not import legacy content"),
    ] {
        fs::write(&fixture.manifest, manifest).unwrap();
        if invalid_body {
            fs::write(&fixture.first_body, br"{\rtf1\ansi missing close").unwrap();
        }
        let hashes = fixture.hashes();
        open_from_picker(&mut host, &fixture.package, &ctx);
        let problem = host.root.problem.take().unwrap();
        assert!(problem.contains(message), "{problem}");
        assert!(host.children.is_empty());
        assert!(host.root.dirty());
        assert_eq!(host.root.project.get(pending).unwrap().text, "Pending");
        assert_eq!(fixture.hashes(), hashes);
        assert_eq!(fs::read(&native).unwrap(), native_bytes);
        assert_eq!(fs::read_dir(&fixture.directory).unwrap().count(), 2);
    }
}

#[test]
fn llo_t05_current_sources_and_native_save_paths() {
    let fixture = Fixture::new();
    let media = fixture.content.with_extension("webarchive");
    fs::write(&media, ARCHIVE).unwrap();
    let ctx = egui::Context::default();
    for (trial, path) in fixture.sources().into_iter().enumerate() {
        let mut host = startup_host();
        open_from_picker(&mut host, path, &ctx);
        assert!(host.root.path.is_none());
        let item = host.root.project.get(fixture.document).unwrap();
        assert_eq!(item.text, "First body.");
        assert!(
            item.attachments
                .iter()
                .any(|item| item.name == "content.webarchive")
        );
        let native = fixture
            .directory
            .join(format!("Current-{trial}.scbr"));
        assert!(
            host.root
                .save_project_with_destination(false, MANUAL, |_| Some(native.clone()))
        );
        assert!(host.root.close_project(&ctx, ViewportId::ROOT));
        open(&mut host, &native, &ctx);
        assert_eq!(host.root.path.as_ref(), Some(&native));
        host.root.edited();
        assert!(
            host.root
                .save_project_with_destination(false, MANUAL, |_| panic!(
                    "already has destination"
                ))
        );
    }
}

#[test]
fn llo_t06_legacy_optional_fields_empty_and_unsupported_feedback() {
    let fixture = LegacyFixture::ordinary();
    let ctx = egui::Context::default();
    for (trial, path) in fixture.routes().into_iter().enumerate() {
        let mut host = startup_host();
        open_from_picker(&mut host, path, &ctx);
        assert!(host.root.problem.is_none(), "{:?}", host.root.problem);
        let destination = fixture.directory.join(format!("Empty-{trial}.scbr"));
        assert!(
            host.root
                .save_project_with_destination(false, MANUAL, |_| Some(destination.clone()))
        );
        let saved = Project::read(&destination).unwrap();
        for id in fixture.ids {
            for project in [&host.root.project, &saved] {
                let item = project.get(id).unwrap();
                assert!(item.notes.is_none());
                assert!(item.synopsis.is_none());
            }
        }
    }

    fs::write(
        fixture.first_body.with_file_name("5.notes.standin"),
        "Unverified notes data",
    )
    .unwrap();
    let mut host = startup_host();
    open_from_picker(&mut host, &fixture.package, &ctx);
    let problem = host.root.problem.take().unwrap();
    assert!(
        problem.contains("Incomplete import") && problem.contains("5.notes.standin"),
        "{problem}"
    );
    assert!(
        host.root
            .project
            .get(fixture.ids[4])
            .unwrap()
            .notes
            .is_none()
    );
}

mod mobile;
mod notes;

mod linked_notes;
