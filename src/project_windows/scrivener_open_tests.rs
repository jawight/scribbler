mod saved_search;

use super::*;
use crate::SaveMode;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};
use uuid::Uuid;

struct Fixture {
    directory: PathBuf,
    package: PathBuf,
    manifest: PathBuf,
    content: PathBuf,
    second_content: PathBuf,
    document: Uuid,
}

impl Fixture {
    fn new() -> Self {
        Self::new_in(&std::env::temp_dir())
    }

    fn new_in(parent: &Path) -> Self {
        let directory = parent.join(format!("scribbler-project-open-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let package = directory.join("Fixture.ScRiV");
        let manifest = package.join("Fixture.ScRiVx");
        let [draft, research, trash, folder, document, second] =
            std::array::from_fn::<_, 6, _>(|_| Uuid::new_v4());
        let content = package
            .join("Files/Data")
            .join(document.to_string())
            .join("content.rtf");
        let second_content = package
            .join("Files/Data")
            .join(second.to_string())
            .join("content.rtf");
        for (path, body) in [
            (&content, br"{\rtf1\ansi First body.}".as_slice()),
            (&second_content, br"{\rtf1\ansi Second body.}".as_slice()),
        ] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        }
        fs::write(
            &manifest,
            format!(
                r#"<ScrivenerProject Version="2.0"><Binder>
            <BinderItem UUID="{draft}" Type="DraftFolder"><Title>Draft</Title><Children>
            <BinderItem UUID="{folder}" Type="Folder"><Title>Chapter</Title><Children>
            <BinderItem UUID="{document}" Type="Text"><Title>First</Title>
            <TextSettings><Target Type="Words" Min="invalid">1200</Target></TextSettings>
            </BinderItem>
            <BinderItem UUID="{second}" Type="Text"><Title>Second</Title></BinderItem>
            </Children></BinderItem></Children></BinderItem>
            <BinderItem UUID="{research}" Type="ResearchFolder"><Title>Research</Title></BinderItem>
            <BinderItem UUID="{trash}" Type="TrashFolder"><Title>Trash</Title></BinderItem>
            </Binder></ScrivenerProject>"#
            ),
        )
        .unwrap();
        Self {
            directory,
            package,
            manifest,
            content,
            second_content,
            document,
        }
    }

    fn sources(&self) -> [&Path; 2] {
        [&self.package, &self.manifest]
    }

    fn hashes(&self) -> Vec<Vec<u8>> {
        [&self.manifest, &self.content, &self.second_content]
            .map(|path| Sha256::digest(fs::read(path).unwrap()).to_vec())
            .into()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.directory).unwrap();
    }
}

fn open(host: &mut ProjectWindows, path: &Path, ctx: &egui::Context) {
    host.open(
        ViewportId::ROOT,
        OpenProject {
            path: path.into(),
            template: None,
        },
        ctx,
    );
}

#[test]
fn osp_t01_package_and_manifest_open_edit_and_save_as_native_projects() {
    let fixture = Fixture::new();
    let hashes = fixture.hashes();
    let ctx = egui::Context::default();
    for (trial, path) in fixture.sources().into_iter().enumerate() {
        assert!(crate::is_openable_project(path));
        let mut workspace = Workspace::blank();
        workspace.startup = true;
        let mut host = ProjectWindows::new(workspace);
        host.root.choose_project_to_open(&ctx, || Some(path.into()));
        let request = host.root.window.as_mut().unwrap().open.take().unwrap();
        host.open(ViewportId::ROOT, request, &ctx);
        assert!(host.children.is_empty());
        assert!(!host.root.startup);
        assert!(host.root.path.is_none());
        assert!(
            host.root
                .problem
                .take()
                .unwrap()
                .contains("invalid document target fields")
        );
        let chapter = &host.root.project.items[0].children[0];
        assert_eq!(chapter.title, "Chapter");
        assert_eq!(chapter.children[0].title, "First");
        assert_eq!(chapter.children[0].text, "First body.");
        assert_eq!(chapter.children[1].title, "Second");
        assert_eq!(chapter.children[1].text, "Second body.");
        let target = host
            .root
            .project
            .targets
            .as_ref()
            .unwrap()
            .document_target(fixture.document);
        assert_eq!(target.goal, 1200);

        let mode = SaveMode::Manual { snapshots: false };
        host.root.project.get_mut(fixture.document).unwrap().text = "Pending edit".into();
        host.root.edited();
        assert!(
            !host
                .root
                .save_project_with_destination(false, mode, |_| None)
        );
        assert!(host.root.path.is_none());
        assert!(host.root.dirty());
        assert_eq!(
            host.root.project.get(fixture.document).unwrap().text,
            "Pending edit"
        );
        assert!(
            !host
                .root
                .save_project_with_destination(false, mode, |_| Some(fixture.manifest.clone()))
        );
        assert!(
            !host
                .root
                .save_project_with_destination(false, mode, |_| Some(
                    fixture.package.join("Nested.scbr")
                ))
        );
        assert!(!fixture.package.join("Nested.scbr").exists());

        let destination = fixture.directory.join(format!("Converted {trial}"));
        assert!(
            host.root
                .save_project_with_destination(false, mode, |_| Some(destination.clone()))
        );
        let destination = destination.with_extension("scbr");
        assert_eq!(host.root.path.as_ref(), Some(&destination));
        assert_eq!(
            Project::read(&destination)
                .unwrap()
                .get(fixture.document)
                .unwrap()
                .text,
            "Pending edit"
        );
        host.root.project.get_mut(fixture.document).unwrap().text = "Second edit".into();
        host.root.edited();
        assert!(
            host.root
                .save_project_with_destination(false, mode, |_| panic!("destination already set"))
        );
        assert!(host.root.close_project(&ctx, ViewportId::ROOT));
        open(&mut host, &destination, &ctx);
        assert_eq!(
            host.root.project.get(fixture.document).unwrap().text,
            "Second edit"
        );
        assert_eq!(fixture.hashes(), hashes);
    }
}

#[test]
fn osp_t02_explicit_launch_skips_restore_and_running_projects_stay_independent() {
    let fixture = Fixture::new();
    let native = fixture.directory.join("Previous.scbr");
    Project::new("Previous").write(&native).unwrap();
    let settings = fixture.directory.join("preferences.json");
    let mut previous = Workspace::blank();
    previous.open_project_at(native.clone());
    previous.preferences.reopen_last_project = true;
    previous
        .preferences
        .record_quit_sessions(vec![previous.workspace_session().unwrap()], false);
    previous.preferences.write(&settings).unwrap();
    let ctx = egui::Context::default();
    for path in fixture.sources() {
        let mut cold = Workspace::blank();
        cold.preferences_path = Some(settings.clone());
        cold.startup = true;
        assert!(cold.restore_session(Some(path.into()), false).is_empty());
        assert!(!cold.startup);
        assert!(cold.path.is_none());
        assert!(cold.project.get(fixture.document).is_some());

        let mut warm = Workspace::blank();
        warm.open_project_at(native.clone());
        let native_document = warm.selected.unwrap();
        warm.project.get_mut(native_document).unwrap().text = "Native pending edit".into();
        warm.edited();
        let mut host = ProjectWindows::new(warm);
        open(&mut host, path, &ctx);
        assert_eq!(host.root.path.as_ref(), Some(&native));
        assert_eq!(
            host.root.project.get(native_document).unwrap().text,
            "Native pending edit"
        );
        assert!(host.root.dirty());
        assert_eq!(host.children.len(), 1);
        assert!(host.children[0].1.path.is_none());
        assert!(host.children[0].1.project.get(fixture.document).is_some());
    }
}

#[test]
fn osp_t03_invalid_sources_preserve_pending_edits_and_startup_retry() {
    let fixture = Fixture::new();
    let hashes = fixture.hashes();
    let malformed = fixture.package.join("Malformed.scrivx");
    fs::write(&malformed, b"<invalid").unwrap();
    let missing = fixture.directory.join("Missing.scriv");
    fs::create_dir(&missing).unwrap();
    let native = fixture.directory.join("Native.scbr");
    Project::new("Native").write(&native).unwrap();
    let native_bytes = fs::read(&native).unwrap();
    let mut warm = Workspace::blank();
    warm.open_project_at(native.clone());
    let document = warm.selected.unwrap();
    warm.project.get_mut(document).unwrap().text = "Pending native edit".into();
    warm.edited();
    let ctx = egui::Context::default();
    let mut host = ProjectWindows::new(warm);
    host.root.choose_project_to_open(&ctx, || None);
    assert!(host.root.window.as_ref().unwrap().open.is_none());
    assert!(host.root.problem.is_none());
    assert!(host.root.dirty());
    assert_eq!(
        host.root.project.get(document).unwrap().text,
        "Pending native edit"
    );
    for path in [&malformed, &missing] {
        open(&mut host, path, &ctx);
        assert!(
            host.root
                .problem
                .take()
                .unwrap()
                .starts_with("Could not open the Scrivener project.")
        );
        assert!(host.children.is_empty());
        assert!(host.root.dirty());
        assert_eq!(
            host.root.project.get(document).unwrap().text,
            "Pending native edit"
        );
    }
    assert_eq!(fs::read(&native).unwrap(), native_bytes);
    assert_eq!(fs::read(&malformed).unwrap(), b"<invalid");
    assert!(fs::read_dir(&missing).unwrap().next().is_none());
    assert_eq!(fixture.hashes(), hashes);

    let mut cold = Workspace::blank();
    cold.startup = true;
    cold.preferences.show_project_chooser = false;
    assert!(cold.restore_session(Some(missing), false).is_empty());
    assert!(
        cold.problem
            .take()
            .unwrap()
            .starts_with("Could not open the Scrivener project.")
    );
    let mut host = ProjectWindows::new(cold);
    assert!(host.root_should_be_visible());
    assert!(host.root.path.is_none());
    open(&mut host, &native, &ctx);
    assert!(host.root.problem.is_none());
    assert_eq!(host.root.path, Some(native));
    assert!(host.children.is_empty());
}

#[cfg(unix)]
#[test]
fn project_formats_a03_open_rejects_symlinked_payload_and_preserves_dirty_workspace() {
    let fixture = Fixture::new();
    let payload = fixture.content.parent().unwrap();
    let external_payload = fixture.directory.join("External Payload");
    fs::rename(payload, &external_payload).unwrap();
    std::os::unix::fs::symlink(&external_payload, payload).unwrap();

    let native_path = fixture.directory.join("Current.scbr");
    let project = Project::new("Current");
    let project_id = project.id;
    project.write(&native_path).unwrap();
    let saved_bytes = fs::read(&native_path).unwrap();
    let mut workspace = Workspace::blank();
    workspace.open_project_at(native_path.clone());
    let document = workspace.selected.unwrap();
    workspace.project.get_mut(document).unwrap().text = "Unsaved edit".into();
    workspace.edited();

    let ctx = egui::Context::default();
    let mut host = ProjectWindows::new(workspace);
    host.root
        .choose_project_to_open(&ctx, || Some(fixture.package.clone()));
    let request = host.root.window.as_mut().unwrap().open.take().unwrap();
    host.open(ViewportId::ROOT, request, &ctx);

    let problem = host.root.problem.as_deref().unwrap();
    assert!(problem.starts_with("Could not open the Scrivener project."));
    assert!(problem.contains("A package member is a symbolic link."));
    assert!(host.children.is_empty());
    assert_eq!(host.root.project.id, project_id);
    assert_eq!(host.root.path.as_ref(), Some(&native_path));
    assert_eq!(host.root.selected, Some(document));
    assert_eq!(
        host.root.project.get(document).unwrap().text,
        "Unsaved edit"
    );
    assert!(host.root.dirty());
    assert_eq!(fs::read(&native_path).unwrap(), saved_bytes);
}

#[test]
fn mobile_open_created_project_retries_incomplete_transfer_and_preserves_both_projects() {
    let fixture = Fixture::new();
    let identity = Uuid::new_v4();
    let inventory_id = Uuid::new_v4();
    let mobile = fixture.package.join("Mobile");
    let data = mobile.join("Data");
    fs::create_dir(&mobile).unwrap();
    fs::rename(fixture.package.join("Files/Data"), &data).unwrap();
    let body = data.join(fixture.document.to_string()).join("content.rtf");
    let notes = body.with_file_name("notes.rtf");
    let body_bytes = fs::read(&body).unwrap();
    let notes_bytes = br"{\rtf1\ansi Mobile notes.}";
    let binder = mobile.join("binder.mob");
    let inventory = data.join(format!("{inventory_id}.checksums"));
    let inventory_text = format!(
        "{0}/content.rtf=98f9fa81e2b2bac15c16129048b368425b9e5228\n{0}/notes.rtf",
        fixture.document,
    );
    let binder_text = fs::read_to_string(&fixture.manifest).unwrap().replace(
        r#"Version="2.0""#,
        &format!(r#"Version="2.0" Identifier="{identity}" Checksums="{inventory_id}""#),
    );
    fs::write(&binder, binder_text).unwrap();
    fs::remove_file(&fixture.manifest).unwrap();
    let snapshot = || {
        fn read_tree(path: &Path, files: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>) {
            for entry in fs::read_dir(path).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    read_tree(&path, files);
                } else {
                    files.insert(path.clone(), fs::read(path).unwrap());
                }
            }
        }
        let mut files = std::collections::BTreeMap::new();
        read_tree(&fixture.package, &mut files);
        files
    };

    let active = fixture.directory.join("Active.scbr");
    Project::new("Active").write(&active).unwrap();
    let active_bytes = fs::read(&active).unwrap();
    let mut root = Workspace::blank();
    root.open_project_at(active.clone());
    let item = root.selected.unwrap();
    root.project.get_mut(item).unwrap().text = "Unsaved active manuscript.".into();
    root.edited();
    let active_project = root.project.clone();
    let ctx = egui::Context::default();
    let mut host = ProjectWindows::new(root);
    let refused = |host: &mut ProjectWindows, message: &str| {
        let before = snapshot();
        open(host, &fixture.package, &ctx);
        assert!(host.children.is_empty());
        let problem = host.root.problem.take().unwrap();
        assert!(problem.contains(message), "{problem}");
        assert!(problem.contains("try Open again"));
        assert_eq!(host.root.path.as_ref(), Some(&active));
        assert_eq!(host.root.project, active_project);
        assert!(host.root.dirty());
        assert_eq!(fs::read(&active).unwrap(), active_bytes);
        assert_eq!(snapshot(), before);
    };

    refused(&mut host, "declared transfer inventory is missing");
    fs::write(&inventory, &inventory_text).unwrap();
    refused(&mut host, "declared item is missing");
    fs::write(&notes, notes_bytes).unwrap();
    fs::write(&body, br"{\rtf1\ansi Changed mobile body.}").unwrap();
    refused(&mut host, "failed verification");
    fs::write(&body, &body_bytes).unwrap();

    let before = snapshot();
    open(&mut host, &fixture.package, &ctx);
    assert_eq!(host.children.len(), 1);
    assert_eq!(host.root.project, active_project);
    assert!(host.root.dirty());
    let imported = &mut host.children[0].1;
    assert_eq!(imported.project.id, identity);
    let document = imported.project.get_mut(fixture.document).unwrap();
    assert_eq!(document.text, "First body.");
    assert_eq!(document.notes.as_deref(), Some("Mobile notes."));
    document.text = "Edited in the independent workspace.".into();
    imported.edited();
    let mode = SaveMode::Manual { snapshots: false };
    assert!(!imported.save_project_with_destination(false, mode, |_| None));
    assert!(!imported.save_project_with_destination(false, mode, |_| {
        Some(fixture.package.join("Forbidden.scbr"))
    }));
    let converted = fixture.directory.join("Converted.scbr");
    assert!(imported.save_project_with_destination(false, mode, |_| Some(converted.clone())));
    let reopened = Project::read(&converted).unwrap();
    assert_eq!(reopened.id, identity);
    let document = reopened.get(fixture.document).unwrap();
    assert_eq!(document.text, "Edited in the independent workspace.");
    assert_eq!(document.notes.as_deref(), Some("Mobile notes."));
    assert_eq!(fs::read(&active).unwrap(), active_bytes);
    assert_eq!(snapshot(), before);
    assert!(fixture.package.join("Files").is_dir());
}

#[test]
fn pending_mobile_open_cancel_and_desktop_only_preserve_dirty_requesting_window() {
    let fixture = Fixture::new();
    let identity = Uuid::new_v4();
    let checksums = Uuid::new_v4();
    let desktop = fs::read_to_string(&fixture.manifest).unwrap().replace(
        r#"Version="2.0""#,
        &format!(r#"Version="2.0" Identifier="{identity}" ModID="shared""#),
    );
    fs::write(&fixture.manifest, &desktop).unwrap();
    let binder = fixture.package.join("Mobile/binder.mob");
    fs::create_dir_all(binder.parent().unwrap()).unwrap();
    fs::write(
        &binder,
        desktop
            .replace(
                "ModID=\"shared\"",
                &format!(r#"ModID="shared" Checksums="{checksums}""#),
            )
            .replace(
                "<Title>First</Title>",
                "<Title>Pending mobile title</Title>",
            ),
    )
    .unwrap();
    let mut before = fixture.hashes();
    before.push(Sha256::digest(fs::read(&binder).unwrap()).to_vec());

    let ctx = egui::Context::default();
    let mut root = Workspace::blank();
    root.startup = false;
    let mut host = ProjectWindows::new(root);
    let active = fixture.directory.join("Active.scbr");
    Project::new("Active").write(&active).unwrap();
    open(&mut host, &active, &ctx);
    let requester = host.children[0].0;
    let item = host.children[0].1.selected.unwrap();
    host.children[0].1.project.get_mut(item).unwrap().text = "Unsaved witness".into();
    host.children[0].1.edited();
    let request = || OpenProject {
        path: fixture.package.clone(),
        template: None,
    };

    host.open(requester, request(), &ctx);
    assert_eq!(host.children.len(), 1);
    assert!(
        host.children[0]
            .1
            .mobile_open_prompt
            .as_ref()
            .unwrap()
            .1
            .contains("inventory is missing")
    );
    host.children[0].1.resolve_mobile_open(false);
    assert!(host.children[0].1.mobile_open_prompt.is_none());
    assert!(
        host.children[0]
            .1
            .window
            .as_ref()
            .unwrap()
            .open_desktop_after_mobile
            .is_none()
    );
    assert_eq!(
        host.children[0].1.project.get(item).unwrap().text,
        "Unsaved witness"
    );
    assert!(host.children[0].1.dirty());

    host.open(requester, request(), &ctx);
    host.children[0].1.resolve_mobile_open(true);
    let path = host.children[0]
        .1
        .window
        .as_mut()
        .unwrap()
        .open_desktop_after_mobile
        .take()
        .unwrap();
    host.open_project(
        requester,
        OpenProject {
            path,
            template: None,
        },
        ProjectSource::DesktopAfterMobile,
        &ctx,
    );
    assert_eq!(host.children.len(), 2);
    assert_eq!(
        host.children[0].1.project.get(item).unwrap().text,
        "Unsaved witness"
    );
    assert!(host.children[0].1.dirty());
    assert!(host.children[0].1.mobile_open_prompt.is_none());
    let converted = host.children[1].1.project.get(fixture.document).unwrap();
    assert_eq!(converted.title, "First");
    assert_eq!(converted.text, "First body.");
    let mut after = fixture.hashes();
    after.push(Sha256::digest(fs::read(&binder).unwrap()).to_vec());
    assert_eq!(after, before);
}

#[cfg(target_os = "macos")]
mod legacy;

#[test]
fn scmi_t08_detached_file_open_preserves_active_native_project() {
    detached_file_open_preserves_active_native_project(None);
}

#[test]
fn nsi_t06_detached_file_open_preserves_active_native_project() {
    detached_file_open_preserves_active_native_project(Some("<Styles><Style>"));
}

fn detached_file_open_preserves_active_native_project(styles: Option<&str>) {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    fs::create_dir_all(&target).unwrap();
    let fixture = Fixture::new_in(&target);
    let stylesheet = fixture.package.join("Files/styles.xml");
    if let Some(styles) = styles {
        fs::write(&stylesheet, styles).unwrap();
    }
    let source_hashes = fixture.hashes();
    let detached = fixture.directory.join("Detached.scrivx");
    fs::copy(&fixture.manifest, &detached).unwrap();

    let ctx = egui::Context::default();
    let mut workspace = Workspace::blank();
    workspace.startup = false;
    let mut host = ProjectWindows::new(workspace);
    let native = fixture.directory.join("Active.scbr");
    Project::new("Active").write(&native).unwrap();
    open(&mut host, &native, &ctx);
    let requester = host.children[0].0;
    let selected = host.children[0].1.selected.unwrap();
    host.children[0].1.project.get_mut(selected).unwrap().text = "Unsaved witness".into();
    host.children[0].1.edited();

    host.open(
        requester,
        OpenProject {
            path: detached,
            template: None,
        },
        &ctx,
    );
    assert_eq!(host.children.len(), 1);
    let active = &host.children[0].1;
    assert!(
        active
            .problem
            .as_ref()
            .unwrap()
            .contains("accompanying Files directory")
    );
    assert_eq!(active.path.as_deref(), Some(native.as_path()));
    assert!(active.dirty());
    assert_eq!(
        active.project.get(selected).unwrap().text,
        "Unsaved witness"
    );

    host.open(
        requester,
        OpenProject {
            path: fixture.manifest.clone(),
            template: None,
        },
        &ctx,
    );
    assert_eq!(host.children.len(), 2);
    assert!(host.children[1].1.path.is_none());
    assert_eq!(
        host.children[0].1.project.get(selected).unwrap().text,
        "Unsaved witness"
    );
    assert_eq!(fixture.hashes(), source_hashes);
    if let Some(styles) = styles {
        assert_eq!(fs::read_to_string(stylesheet).unwrap(), styles);
    }
}

#[test]
fn scmi_t01_inspector_renders_imported_fields_after_native_reopen() {
    fn labels(shape: &egui::Shape, text: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(shape) => text.push(shape.galley.job.text.clone()),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    labels(shape, text);
                }
            }
            _ => {}
        }
    }

    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    fs::create_dir_all(&target).unwrap();
    let fixture = Fixture::new_in(&target);
    let definitions = r#"<CustomMetaDataSettings>
        <MetaDataField ID="1"><Title>Clue</Title></MetaDataField>
        <MetaDataField ID="2" Type="Checkbox"><Title>Reviewed</Title><Default>Yes</Default></MetaDataField>
        <MetaDataField ID="3" Type="List"><Title>Stage</Title><ListOptions None="Unscheduled"><Option ID="0">Ready</Option></ListOptions></MetaDataField>
        <MetaDataField ID="4" Type="Date" DateType="Custom" Absolute="Yes"><Title>Deadline</Title><DateFormat>yyyy-MM-dd HH:mm</DateFormat></MetaDataField>
    </CustomMetaDataSettings>"#;
    let values = r#"<MetaData><CustomMetaData>
        <MetaDataItem><FieldID>1</FieldID><Value>Ébauche &amp; notes</Value></MetaDataItem>
        <MetaDataItem><FieldID>2</FieldID><Value>No</Value></MetaDataItem>
        <MetaDataItem><FieldID>3</FieldID><Value>0</Value></MetaDataItem>
        <MetaDataItem><FieldID>4</FieldID><Value>2024-04-17 23:45:00.12345</Value></MetaDataItem>
    </CustomMetaData></MetaData>"#;
    let source = fs::read_to_string(&fixture.manifest)
        .unwrap()
        .replace("<Binder>", &format!("{definitions}<Binder>"))
        .replace(
            "<Title>First</Title>",
            &format!("<Title>First</Title>{values}"),
        );
    fs::write(&fixture.manifest, source).unwrap();
    let hashes = fixture.hashes();

    for (index, path) in fixture.sources().into_iter().enumerate() {
        let mut workspace = Workspace::blank();
        workspace.startup = true;
        let mut host = ProjectWindows::new(workspace);
        let ctx = egui::Context::default();
        open(&mut host, path, &ctx);
        let native = fixture
            .directory
            .join(format!("Converted {index}.scbr"));
        assert!(host.root.save_project_with_destination(
            false,
            SaveMode::Manual { snapshots: false },
            |_| Some(native.clone()),
        ));
        let project = Project::read(&native).unwrap();
        for project in [&host.root.project, &project] {
            let chapter = &project.items[0].children[0];
            let mut definitions = project.metadata.clone();
            for (index, expected) in [(0, "Ready"), (1, "Unscheduled")] {
                let mut item = chapter.children[index].clone();
                let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    crate::metadata_view::item_fields(ui, &mut definitions, &mut item, None);
                });
                let mut rendered = Vec::new();
                for shape in output.shapes {
                    labels(&shape.shape, &mut rendered);
                }
                for label in ["Clue", "Reviewed", "Stage", "Deadline", expected] {
                    assert!(
                        rendered.iter().any(|text| text == label),
                        "{label}: {rendered:?}"
                    );
                }
                if index == 0 {
                    assert!(rendered.iter().any(|text| text == "Ébauche & notes"));
                    #[cfg(target_os = "macos")]
                    assert!(rendered.iter().any(|text| text == "2024-04-17 23:45"));
                }
            }
        }
    }
    assert_eq!(fixture.hashes(), hashes);
}

#[test]
fn project_ownership_cancel_retry_and_desktop_workspace_preserve_original() {
    use crate::project_ownership::Choice;

    let fixture = Fixture::new();
    let lock = fixture.package.join("Files/user.lock");
    let ownership = b"platform=mac\nhost=other-computer\nuser=Another Owner\napp=Scrivener\n";
    fs::write(&lock, ownership).unwrap();
    let source_hashes = fixture.hashes();
    let index = fixture.package.join("Files/search.indexes");
    fs::write(&index, b"stale search data").unwrap();
    let ctx = egui::Context::default();
    let active_path = fixture.directory.join("Active.scbr");
    Project::new("Already open workspace").write(&active_path).unwrap();
    let mut root = Workspace::blank();
    root.open_native_project_at(active_path);
    let item = root.selected.unwrap();
    root.project.get_mut(item).unwrap().text = "Unsaved witness".into();
    root.edited();
    let mut host = ProjectWindows::new(root);

    open(&mut host, &fixture.package, &ctx);
    assert!(host.root.ownership_prompt.is_some());
    assert!(host.children.is_empty());
    host.root.resolve_ownership(Choice::Cancel, |_| panic!("Cancel must not choose a destination"));
    assert!(host.root.ownership_prompt.is_none());
    assert!(host.children.is_empty());

    open(&mut host, &fixture.manifest, &ctx);
    assert!(host.root.ownership_prompt.is_some());
    host.root.resolve_ownership(Choice::MakeCopy, |_| None);
    let request = host.root.window.as_mut().unwrap().open_after_ownership.take().unwrap();
    host.open_project(
        ViewportId::ROOT,
        OpenProject { path: request.path, template: None },
        ProjectSource::AfterOwnership(request.destination),
        &ctx,
    );
    assert_eq!(host.children.len(), 1);
    assert_eq!(host.root.project.get(item).unwrap().text, "Unsaved witness");
    assert!(host.root.dirty());
    let workspace = &host.children[0].1;
    assert_eq!(workspace.scrivener_source_directory.as_deref(), Some(fixture.package.as_path()));
    assert_eq!(workspace.project.get(fixture.document).unwrap().text, "First body.");
    assert_eq!(fs::read(lock).unwrap(), ownership);
    assert_eq!(fs::read(index).unwrap(), b"stale search data");
    assert_eq!(fixture.hashes(), source_hashes);
}

#[test]
fn project_ownership_duplicate_refuses_occupied_destination_then_opens_retry() {
    use crate::project_ownership::Choice;

    let fixture = Fixture::new();
    let lock = fixture.package.join("Files/user.lock");
    let ownership = b"host=remote-host\nuser=Remote Writer\napp=Scrivener";
    fs::write(&lock, ownership).unwrap();
    let hashes = fixture.hashes();
    let destination = fixture.directory.join("Project Copy.2.scriv");
    fs::create_dir(&destination).unwrap();
    let witness = destination.join("Keep.txt");
    fs::write(&witness, b"Keep existing destination").unwrap();
    let ctx = egui::Context::default();
    let mut root = Workspace::blank();
    root.startup = true;
    let mut host = ProjectWindows::new(root);
    let choose = |host: &mut ProjectWindows| {
        open(host, &fixture.package, &ctx);
        assert!(host.root.ownership_prompt.is_some());
        host.root.resolve_ownership(Choice::MakeCopy, |_| Some(destination.clone()));
        let request = host.root.window.as_mut().unwrap().open_after_ownership.take().unwrap();
        host.open_project(
            ViewportId::ROOT,
            OpenProject { path: request.path, template: None },
            ProjectSource::AfterOwnership(request.destination),
            &ctx,
        );
    };

    choose(&mut host);
    assert!(host.root.startup);
    assert!(host.root.problem.take().unwrap().contains("Could not make a project copy"));
    assert_eq!(fs::read(&witness).unwrap(), b"Keep existing destination");
    fs::remove_file(witness).unwrap();
    fs::remove_dir(&destination).unwrap();

    choose(&mut host);
    assert!(!host.root.startup);
    assert_eq!(host.root.scrivener_source_directory.as_deref(), Some(destination.as_path()));
    assert!(destination.join("Project Copy.2.scrivx").is_file());
    assert!(!destination.join("Files/user.lock").exists());
    assert_eq!(host.root.project.get(fixture.document).unwrap().text, "First body.");
    assert_eq!(fixture.hashes(), hashes);
    assert_eq!(fs::read(lock).unwrap(), ownership);
}

#[test]
fn project_ownership_copy_discards_invalid_and_concurrently_changed_destinations() {
    use scribbler::interchange::{open_scrivener_with_warnings, scrivener_ownership::duplicate};

    let fixture = Fixture::new();
    let destination = fixture.directory.join("Copy.scriv");
    let lock = fixture.package.join("Files/user.lock");
    fs::write(&lock, b"source writer").unwrap();
    let initial = fixture.hashes();
    let result = duplicate(&fixture.package, &destination, |_| {
        assert!(!destination.exists());
        Err(std::io::Error::other("simulated importer failure"))
    });
    assert!(result.is_err());
    assert!(!destination.exists());
    assert_eq!(fixture.hashes(), initial);
    assert_eq!(fs::read(&lock).unwrap(), b"source writer");

    let result = duplicate(&fixture.package, &destination, |path| {
        let opened = open_scrivener_with_warnings(path)?;
        fs::write(&fixture.content, br"{\rtf1\ansi Concurrently edited source.}")?;
        Ok(opened)
    });
    assert!(result.err().unwrap().to_string().contains("source changed"));
    assert!(!destination.exists());
    assert_eq!(
        fs::read(&fixture.content).unwrap(),
        br"{\rtf1\ansi Concurrently edited source.}"
    );
}
