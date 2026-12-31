use super::*;

const UNSAVED: &str = "Unsaved editor witness";

struct ActiveEditor {
    item: Uuid,
    widget: egui::Id,
    range: egui::text::CCursorRange,
}

impl ActiveEditor {
    fn new(workspace: &mut Workspace, ctx: &egui::Context) -> Self {
        let item = workspace.selected.unwrap();
        workspace.project.get_mut(item).unwrap().text = UNSAVED.into();
        workspace.edited();
        let widget = egui::Id::new("legacy mobile editor witness");
        let range =
            egui::text::CCursorRange::two(egui::text::CCursor::new(1), egui::text::CCursor::new(7));
        let mut editor = egui::text_edit::TextEditState::default();
        editor.cursor.set_char_range(Some(range));
        editor.store(ctx, widget);
        ctx.memory_mut(|memory| memory.request_focus(widget));
        Self {
            item,
            widget,
            range,
        }
    }

    fn assert_preserved(&self, workspace: &Workspace, ctx: &egui::Context) {
        assert!(workspace.dirty());
        assert_eq!(workspace.selected, Some(self.item));
        assert_eq!(workspace.project.get(self.item).unwrap().text, UNSAVED);
        assert_eq!(ctx.memory(|memory| memory.focused()), Some(self.widget));
        assert_eq!(
            egui::TextEdit::load_state(ctx, self.widget)
                .unwrap()
                .cursor
                .char_range(),
            Some(self.range)
        );
    }
}

fn pending_legacy() -> (LegacyFixture, Uuid) {
    let fixture = LegacyFixture::ordinary();
    let incoming_item = Uuid::new_v4();
    let identity = Uuid::new_v4();
    let desktop = fs::read_to_string(&fixture.manifest).unwrap().replace(
        r#"Version="1.5""#,
        &format!(r#"Version="1.5" Identifier="{identity}""#),
    );
    fs::write(&fixture.manifest, &desktop).unwrap();
    let first = fixture.ids[4];
    let moved = format!(
        r#"<BinderItem UUID="{first}" ID="5" Type="Text"><Title>Same Title</Title></BinderItem>"#
    );
    let mobile = fixture.package.join("Mobile");
    fs::create_dir_all(mobile.join("Data").join(first.to_string())).unwrap();
    fs::write(
        mobile.join("binder.mob"),
        desktop.replace(&moved, "")
            .replace(
                "<Title>Research</Title><Children>",
                &format!(
                    r#"<Title>Research</Title><Children>{moved}<BinderItem UUID="{incoming_item}" ID="9" Type="Text"><Title>Incoming only</Title></BinderItem>"#
                ),
            ),
    )
    .unwrap();
    fs::write(
        mobile
            .join("Data")
            .join(first.to_string())
            .join("content.rtf"),
        br"{\rtf1 Incoming body.}",
    )
    .unwrap();
    (fixture, incoming_item)
}

fn cache_only_legacy() -> LegacyFixture {
    let fixture = LegacyFixture::ordinary();
    let mobile = fixture.package.join("Mobile");
    fs::create_dir(&mobile).unwrap();
    fs::write(mobile.join("structure.cache"), "Cached mobile metadata").unwrap();
    fixture
}

fn active_host(fixture: &LegacyFixture, ctx: &egui::Context) -> (ProjectWindows, ActiveEditor) {
    let native = fixture.directory.join("Active.scbr");
    Project::new("Active").write(&native).unwrap();
    let mut host = startup_host();
    open(&mut host, &native, ctx);
    let editor = ActiveEditor::new(&mut host.root, ctx);
    (host, editor)
}

fn assert_desktop(project: &Project, fixture: &LegacyFixture, body: &str) {
    assert_eq!(project.get(fixture.ids[4]).unwrap().text, body);
    assert_eq!(
        project.get(fixture.ids[3]).unwrap().children[0].id,
        fixture.ids[4]
    );
    assert_eq!(project.get(fixture.ids[1]).unwrap().children.len(), 1);
}

fn assert_offer(host: &ProjectWindows, source: &Path) {
    assert!(host.children.is_empty());
    let (path, message) = host.root.mobile_open_prompt.as_ref().unwrap();
    assert_eq!(path, source);
    assert!(message.contains("cannot merge"), "{message}");
    assert!(
        message.contains("remain in the source project"),
        "{message}"
    );
}

#[test]
fn lmf_t01_cancel_legacy_mobile_open_preserves_editor_and_sources() {
    let (fixture, _) = pending_legacy();
    let hashes = fixture.hashes();
    let ctx = egui::Context::default();
    let (mut host, editor) = active_host(&fixture, &ctx);
    for source in fixture.routes() {
        open_from_picker(&mut host, source, &ctx);
        assert_offer(&host, source);
        host.root.resolve_mobile_open(false);
        assert!(host.root.mobile_open_prompt.is_none());
        assert!(host.children.is_empty());
        editor.assert_preserved(&host.root, &ctx);
        assert_eq!(fixture.hashes(), hashes);
    }
}

#[test]
fn lmf_t02_open_desktop_edit_and_reopen_independent_native_copy() {
    let (fixture, incoming_item) = pending_legacy();
    let hashes = fixture.hashes();
    let ctx = egui::Context::default();
    for (trial, source) in fixture.routes().into_iter().enumerate() {
        let (mut host, editor) = active_host(&fixture, &ctx);
        open_from_picker(&mut host, source, &ctx);
        assert_offer(&host, source);
        host.root.resolve_mobile_open(true);
        let path = host
            .root
            .window
            .as_mut()
            .unwrap()
            .open_desktop_after_mobile
            .take()
            .unwrap();
        host.open_project(
            ViewportId::ROOT,
            OpenProject {
                path,
                template: None,
            },
            ProjectSource::DesktopAfterMobile,
            &ctx,
        );
        let [(viewport, imported)] = host.children.as_mut_slice() else {
            panic!("expected independent workspace")
        };
        assert!(imported.problem.is_none(), "{:?}", imported.problem);
        assert!(imported.path.is_none());
        assert_desktop(&imported.project, &fixture, "First marker.");
        assert!(imported.project.get(incoming_item).is_none());
        imported.project.get_mut(fixture.ids[4]).unwrap().text = "First marker. New edit.".into();
        imported.edited();
        let destination = fixture
            .directory
            .join(format!("Converted-{trial}.scbr"));
        assert!(
            imported.save_project_with_destination(false, MANUAL, |_| Some(destination.clone()))
        );
        assert!(imported.close_project(&ctx, *viewport));
        let mut reopened = startup_host();
        open(&mut reopened, &destination, &ctx);
        assert_desktop(&reopened.root.project, &fixture, "First marker. New edit.");
        assert!(reopened.root.project.get(incoming_item).is_none());
        editor.assert_preserved(&host.root, &ctx);
        assert_eq!(fixture.hashes(), hashes);
    }
}

#[test]
fn lmf_t03_ordinary_and_cache_only_legacy_projects_open_normally() {
    let ctx = egui::Context::default();
    for fixture in [LegacyFixture::ordinary(), cache_only_legacy()] {
        let hashes = fixture.hashes();
        for source in fixture.routes() {
            let mut host = startup_host();
            open_from_picker(&mut host, source, &ctx);
            assert!(host.root.mobile_open_prompt.is_none());
            assert!(host.root.problem.is_none(), "{:?}", host.root.problem);
            assert_desktop(&host.root.project, &fixture, "First marker.");
            assert_eq!(fixture.hashes(), hashes);
        }
    }
}

#[test]
fn lmf_t04_legacy_mobile_review_preserves_editor_and_sources() {
    let (pending, _) = pending_legacy();
    let ctx = egui::Context::default();
    let (mut host, editor) = active_host(&pending, &ctx);
    for (fixture, has_pending) in [
        (pending, true),
        (LegacyFixture::ordinary(), false),
        (cache_only_legacy(), false),
    ] {
        let hashes = fixture.hashes();
        for source in fixture.routes() {
            host.root.check_pending_mobile_at(&ctx, source);
            assert!(host.root.mobile_pending_review.is_none());
            if has_pending {
                let message = host.root.problem.take().unwrap();
                assert!(message.contains("does not support reviewing"), "{message}");
                assert!(
                    message.contains("remain in the source project"),
                    "{message}"
                );
            } else {
                assert!(host.root.problem.is_none());
                assert_eq!(host.root.status, "No mobile changes found.");
            }
            editor.assert_preserved(&host.root, &ctx);
            assert_eq!(fixture.hashes(), hashes);
        }
    }
}

#[test]
fn lmf_detection_accepts_each_signal_and_rejects_unsafe_members() {
    let (fixture, _) = pending_legacy();
    let mobile = fixture.package.join("Mobile");
    let binder = mobile.join("binder.mob");
    let contents = fs::read(&binder).unwrap();
    fs::remove_file(&binder).unwrap();
    let ctx = egui::Context::default();
    for source in fixture.routes() {
        let mut host = startup_host();
        open_from_picker(&mut host, source, &ctx);
        assert_offer(&host, source);
        host.root.check_pending_mobile_at(&ctx, source);
        assert!(
            host.root
                .problem
                .take()
                .unwrap()
                .contains("does not support reviewing")
        );
    }

    fs::remove_dir_all(mobile.join("Data")).unwrap();
    fs::write(&binder, contents).unwrap();
    for source in fixture.routes() {
        let mut host = startup_host();
        open_from_picker(&mut host, source, &ctx);
        assert_offer(&host, source);
        host.root.check_pending_mobile_at(&ctx, source);
        assert!(
            host.root
                .problem
                .take()
                .unwrap()
                .contains("does not support reviewing")
        );
    }

    std::os::unix::fs::symlink(&fixture.directory, mobile.join("Data")).unwrap();
    for source in fixture.routes() {
        let mut host = startup_host();
        open_from_picker(&mut host, source, &ctx);
        assert_offer(&host, source);
        assert!(
            host.root
                .mobile_open_prompt
                .as_ref()
                .unwrap()
                .1
                .contains("could not be read")
        );
        host.root.check_pending_mobile_at(&ctx, source);
        assert!(host.root.problem.take().unwrap().contains("symbolic link"));
    }
}

#[test]
fn lmf_t05_current_matching_and_divergent_revisions_apply() {
    let ctx = egui::Context::default();
    for (revision, marker) in [
        ("desktop", "Matching revision body."),
        ("mobile", "Divergent revision body."),
    ] {
        let fixture = Fixture::new();
        let identity = Uuid::new_v4();
        let inventory = Uuid::new_v4();
        let added = Uuid::new_v4();
        let desktop = fs::read_to_string(&fixture.manifest)
            .unwrap()
            .replace(r#" Min="invalid""#, "")
            .replace(
                r#"Version="2.0""#,
                &format!(r#"Version="2.0" Identifier="{identity}" ModID="desktop""#),
            );
        fs::write(&fixture.manifest, &desktop).unwrap();
        let mobile = fixture.package.join("Mobile");
        let data = mobile.join("Data");
        fs::create_dir_all(data.join(added.to_string())).unwrap();
        fs::write(
            mobile.join("binder.mob"),
            desktop
                .replace(
                    r#"ModID="desktop""#,
                    &format!(r#"ModID="{revision}" Checksums="{inventory}""#),
                )
                .replacen(
                    "<Title>Chapter</Title><Children>",
                    &format!(
                        r#"<Title>Chapter</Title><Children><BinderItem UUID="{added}" Type="Text"><Title>Incoming item</Title></BinderItem>"#
                    ),
                    1,
                ),
        )
        .unwrap();
        fs::write(
            data.join(format!("{inventory}.checksums")),
            format!("{added}/content.rtf"),
        )
        .unwrap();
        fs::write(
            data.join(added.to_string()).join("content.rtf"),
            format!(r"{{\rtf1 {marker}}}"),
        )
        .unwrap();
        for source in fixture.sources() {
            let mut host = startup_host();
            open_from_picker(&mut host, source, &ctx);
            assert!(host.root.mobile_open_prompt.is_none());
            assert!(host.root.problem.is_none(), "{:?}", host.root.problem);
            let item = host.root.project.get(added).unwrap();
            assert_eq!(item.title, "Incoming item");
            assert_eq!(item.text, marker);
        }
    }
}

fn eligible_legacy(
    fixture: &LegacyFixture,
    divergent: bool,
    mobile: impl FnOnce(String) -> String,
) -> Uuid {
    let identity = Uuid::new_v4();
    let inventory = Uuid::new_v4();
    let desktop = fs::read_to_string(&fixture.manifest).unwrap().replace(
        r#"Version="1.5""#,
        &format!(r#"Version="1.5" Identifier="{identity}" ModID="shared""#),
    );
    fs::write(&fixture.manifest, &desktop).unwrap();
    let mobile_data = fixture.package.join("Mobile/Data");
    fs::create_dir_all(&mobile_data).unwrap();
    let revision = if divergent { "mobile" } else { "shared" };
    fs::write(
        fixture.package.join("Mobile/binder.mob"),
        mobile(
            desktop
                .replace(r#"Version="1.5""#, r#"Version="2.0""#)
                .replace(
                    r#"ModID="shared""#,
                    &format!(r#"ModID="{revision}" Checksums="{inventory}""#),
                ),
        ),
    )
    .unwrap();
    inventory
}

fn mobile_file(fixture: &LegacyFixture, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
    let path = fixture.package.join("Mobile/Data").join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn lmr_t01_matching_changes_preserve_sparse_legacy_data_and_history_through_save() {
    let fixture = LegacyFixture::ordinary();
    let [_, research, _, _, first, second, _, media] = fixture.ids;
    fs::write(
        fixture.package.join("Files/Docs/6_notes.rtf"),
        br"{\rtf1 \b Desktop note.}",
    )
    .unwrap();
    fs::write(
        fixture.package.join("Files/Docs/6_synopsis.txt"),
        "Desktop outline",
    )
    .unwrap();
    let snapshots = fixture.package.join("Snapshots/5.snapshots");
    fs::create_dir(&snapshots).unwrap();
    for name in ["index.xml", "2026-12-12-08-40-29-0700.rtf"] {
        fs::copy(
            fixture.package.join("Snapshots/6.snapshots").join(name),
            snapshots.join(name),
        )
        .unwrap();
    }
    let inventory = eligible_legacy(&fixture, false, |tree| {
        let moved = format!(
            r#"<BinderItem UUID="{first}" ID="5" Type="Text"><Title>Same Title</Title></BinderItem>"#
        );
        tree.replace(&moved, "").replace(
            "<Title>Research</Title><Children>",
            &format!("<Title>Research</Title><Children>{moved}"),
        )
    });
    mobile_file(
        &fixture,
        &format!("{first}/content.rtf"),
        br"{\rtf1 \i Incoming body.}",
    );
    mobile_file(
        &fixture,
        &format!("{first}/notes.rtf"),
        br"{\rtf1 \b Incoming note.}",
    );
    mobile_file(
        &fixture,
        &format!("{first}/synopsis.txt"),
        "Incoming outline",
    );
    mobile_file(
        &fixture,
        &format!("{inventory}.checksums"),
        format!("{first}/content.rtf\n{first}/notes.rtf\n{first}/synopsis.txt"),
    );
    let hashes = fixture.hashes();
    let ctx = egui::Context::default();
    let assert_project = |project: &Project| {
        assert_eq!(project.get(research).unwrap().children[0].id, first);
        let edited = project.get(first).unwrap();
        assert_eq!(edited.text, "Incoming body.");
        assert!(edited.rich_text.is_some());
        assert_eq!(edited.notes.as_deref(), Some("Incoming note."));
        assert!(edited.note_snapshot().formatting().is_some());
        assert_eq!(edited.synopsis.as_deref(), Some("Incoming outline"));
        assert_eq!(edited.text_snapshots.len(), 2);
        assert_eq!(
            edited.text_snapshots[0].captured_at_unix,
            Some(SNAPSHOT_DATE_UNIX)
        );
        assert_eq!(edited.text_snapshots[1].title, "Mobile Sync");
        assert_eq!(edited.text_snapshots[1].text, "First marker.");
        assert!(edited.text_snapshots[1].rich_text.is_some());
        let untouched = project.get(second).unwrap();
        assert_eq!(untouched.text, "Second marker. First Second");
        assert_eq!(
            untouched.rich_text.as_ref().unwrap().links()[0].target,
            ReferenceTarget::Item(first)
        );
        assert_eq!(untouched.notes.as_deref(), Some("Desktop note."));
        assert!(untouched.note_snapshot().formatting().is_some());
        assert_eq!(untouched.synopsis.as_deref(), Some("Desktop outline"));
        assert_eq!(
            untouched.text_snapshots[0].captured_at_unix,
            Some(SNAPSHOT_DATE_UNIX)
        );
        assert!(
            project
                .get(media)
                .unwrap()
                .attachments
                .iter()
                .any(|asset| asset.name == "8.webarchive")
        );
    };
    for (index, route) in fixture.routes().into_iter().enumerate() {
        let mut host = startup_host();
        host.root.preferences.snapshot_before_mobile_update = true;
        open_from_picker(&mut host, route, &ctx);
        assert!(
            host.root.mobile_open_prompt.is_none(),
            "{:?}",
            host.root.mobile_open_prompt
        );
        assert!(host.root.problem.is_none(), "{:?}", host.root.problem);
        assert!(host.root.path.is_none());
        assert_project(&host.root.project);
        let destination = fixture
            .directory
            .join(format!("Merged-{index}.scbr"));
        assert!(
            host.root
                .save_project_with_destination(false, MANUAL, |_| Some(destination.clone()))
        );
        let mut reopened = startup_host();
        open(&mut reopened, &destination, &ctx);
        assert_project(&reopened.root.project);
        assert_eq!(fixture.hashes(), hashes);
    }
}

#[test]
fn lmr_t02_complete_matching_clear_and_incomplete_transfer() {
    let fixture = LegacyFixture::ordinary();
    let first = fixture.ids[4];
    let removed = fixture.ids[6];
    fs::write(
        fixture.package.join("Files/Docs/5_notes.rtf"),
        br"{\rtf1 Prior note.}",
    )
    .unwrap();
    fs::write(
        fixture.package.join("Files/Docs/5_synopsis.txt"),
        "Prior outline",
    )
    .unwrap();
    let inventory = eligible_legacy(&fixture, false, |tree| {
        tree.replace(&format!(r#"<BinderItem UUID="{removed}" ID="7" Type="Text"><Title>Empty</Title></BinderItem>"#), "")
    });
    mobile_file(&fixture, &format!("{first}/synopsis.txt"), b"");
    for (complete, members) in [
        (true, format!("{first}/synopsis.txt")),
        (false, format!("{first}/synopsis.txt\n{first}/notes.rtf")),
    ] {
        mobile_file(&fixture, &format!("{inventory}.checksums"), members);
        let hashes = fixture.hashes();
        for route in fixture.routes() {
            if complete {
                let import = scribbler::interchange::open_scrivener_with_warnings(route).unwrap();
                let item = import.project.get(first).unwrap();
                assert!(item.text.is_empty());
                assert!(item.notes.is_none());
                assert_eq!(item.synopsis.as_deref(), Some(""));
                assert!(import.project.get(removed).is_none());
            } else {
                let Err(error) = scribbler::interchange::open_scrivener_with_warnings(route) else {
                    panic!("incomplete transfer applied");
                };
                assert!(
                    error.to_string().contains("declared item is missing"),
                    "{error}"
                );
                let desktop =
                    scribbler::interchange::open_scrivener_desktop_with_warnings(route).unwrap();
                assert_eq!(
                    desktop.project.get(first).unwrap().synopsis.as_deref(),
                    Some("Prior outline")
                );
                assert!(desktop.project.get(removed).is_some());
            }
            assert_eq!(fixture.hashes(), hashes);
        }
    }
}

#[test]
fn lmr_t03_divergent_precedence_uses_original_dates_for_shared_identity_and_copy() {
    use std::time::{Duration, UNIX_EPOCH};
    let fixture = LegacyFixture::ordinary();
    let [draft, research, _, _, first, second, desktop_only, media] = fixture.ids;
    let mobile_only = Uuid::new_v4();
    let dated = fs::read_to_string(&fixture.manifest).unwrap().replace(
        r#"Type="Text">"#,
        r#"Type="Text" Modified="2024-12-31T17:00:00Z">"#,
    );
    fs::write(&fixture.manifest, dated).unwrap();
    fs::write(fixture.package.join("Files/Docs/5_synopsis.txt"), "Granite").unwrap();
    fs::write(
        fixture.package.join("Files/Docs/7.rtf"),
        br"{\rtf1 Desktop unique.}",
    )
    .unwrap();
    let inventory = eligible_legacy(&fixture, true, |tree| {
        let moved = format!(
            r#"<BinderItem UUID="{first}" ID="5" Type="Text" Modified="2024-12-31T17:00:00Z"><Title>Same Title</Title></BinderItem>"#
        );
        let unique = format!(
            r#"<BinderItem UUID="{desktop_only}" ID="7" Type="Text" Modified="2024-12-31T17:00:00Z"><Title>Empty</Title></BinderItem>"#
        );
        tree.replace(&moved, "").replace(&unique, "").replace(
            "<Title>Research</Title><Children>",
            &format!(r#"<Title>Research</Title><Children>{moved}<BinderItem UUID="{mobile_only}" Type="Text"><Title>Mobile unique</Title></BinderItem>"#),
        )
    });
    let mobile_body = mobile_file(
        &fixture,
        &format!("{first}/content.rtf"),
        br"{\rtf1 \i Cinnamon.}",
    );
    let mobile_synopsis = mobile_file(&fixture, &format!("{first}/synopsis.txt"), "Marzipan");
    mobile_file(&fixture, &format!("{second}/synopsis.txt"), b"");
    mobile_file(
        &fixture,
        &format!("{mobile_only}/content.rtf"),
        br"{\rtf1 Incoming unique.}",
    );
    mobile_file(
        &fixture,
        &format!("{inventory}.checksums"),
        format!(
            "{first}/content.rtf\n{first}/synopsis.txt\n{second}/synopsis.txt\n{mobile_only}/content.rtf"
        ),
    );
    let mobile_binder_path = fixture.package.join("Mobile/binder.mob");
    let mobile_binder = fs::read_to_string(&mobile_binder_path).unwrap();
    for (trial, (desktop_time, mobile_time, mobile_binder_date, winner)) in [
        (0, 1, "2024-12-31T17:00:00Z", "Cinnamon."),
        (1, 0, "2024-12-31T17:00:01Z", "First marker."),
        (1, 1, "2024-12-31T17:00:00Z", "Cinnamon."),
    ]
    .into_iter()
    .enumerate()
    {
        fs::write(
            &mobile_binder_path,
            mobile_binder.replace("2024-12-31T17:00:00Z", mobile_binder_date),
        )
        .unwrap();
        for (path, seconds) in [
            (fixture.first_body.clone(), desktop_time),
            (
                fixture.package.join("Files/Docs/5_synopsis.txt"),
                desktop_time,
            ),
            (mobile_body.clone(), mobile_time),
            (mobile_synopsis.clone(), mobile_time),
        ] {
            fs::File::open(path)
                .unwrap()
                .set_modified(UNIX_EPOCH + Duration::from_secs(1_735_664_400 + seconds))
                .unwrap();
        }
        let hashes = fixture.hashes();
        for (index, route) in fixture.routes().into_iter().enumerate() {
            let project = scribbler::interchange::open_scrivener_with_warnings(route)
                .unwrap()
                .project;
            let assert_result = |project: &Project| {
                assert_eq!(project.get(research).unwrap().children[0].id, first);
                assert!(project.get(draft).is_some());
                let shared = project.get(first).unwrap();
                assert_eq!(shared.text, winner);
                assert!(shared.rich_text.is_some());
                assert_eq!(
                    shared.synopsis.as_deref(),
                    Some(if winner == "Cinnamon." {
                        "Marzipan"
                    } else {
                        "Granite"
                    })
                );
                let counterpart = project.organization_state.as_ref().unwrap();
                let outgoing = counterpart.bookmarks_for(Some(first)).next().unwrap();
                let ReferenceTarget::Item(copy) = outgoing.target else {
                    panic!("missing conflict counterpart")
                };
                let copy_item = project.get(copy).unwrap();
                assert!(copy_item.title.ends_with(" (Conflicted Copy)"));
                assert!(copy_item.rich_text.is_some());
                assert_ne!(copy_item.text, winner);
                assert_eq!(
                    counterpart.bookmarks_for(Some(copy)).next().unwrap().target,
                    ReferenceTarget::Item(first)
                );
                let inherited = project.get(second).unwrap();
                assert_eq!(inherited.synopsis.as_deref(), Some(""));
                assert_eq!(
                    inherited.text_snapshots[0].captured_at_unix,
                    Some(SNAPSHOT_DATE_UNIX)
                );
                assert_eq!(project.get(desktop_only).unwrap().text, "Desktop unique.");
                assert_eq!(project.get(mobile_only).unwrap().text, "Incoming unique.");
                assert!(
                    project
                        .get(media)
                        .unwrap()
                        .attachments
                        .iter()
                        .any(|asset| asset.name == "8.webarchive")
                );
            };
            assert_result(&project);
            let destination = fixture
                .directory
                .join(format!("Divergent-{trial}-{index}.scbr"));
            project.write(&destination).unwrap();
            assert_result(&Project::read(destination).unwrap());
            assert_eq!(fixture.hashes(), hashes);
        }
    }
}

#[test]
fn lmr_t04_unsafe_inputs_keep_editor_and_allow_only_safe_desktop_fallback() {
    for fault in [
        "foreign",
        "missing-id",
        "missing-revision",
        "hierarchy",
        "ambiguous",
        "missing",
        "checksum",
        "outside",
        "unsupported",
        "unsafe-desktop",
    ] {
        let fixture = LegacyFixture::ordinary();
        let first = fixture.ids[4];
        let second = fixture.ids[5];
        let inventory = eligible_legacy(&fixture, false, |tree| tree);
        let binder = fixture.package.join("Mobile/binder.mob");
        let tree = fs::read_to_string(&binder).unwrap();
        let mutate_binder =
            |from: &str, to: &str| fs::write(&binder, tree.replace(from, to)).unwrap();
        let member = format!("{first}/content.rtf");
        let list = format!("{inventory}.checksums");
        mobile_file(&fixture, &member, br"{\rtf1 Incoming change.}");
        mobile_file(&fixture, &list, &member);
        let expected = match fault {
            "foreign" => {
                let id = tree
                    .split(r#"Identifier=""#)
                    .nth(1)
                    .unwrap()
                    .split('"')
                    .next()
                    .unwrap();
                mutate_binder(id, &Uuid::new_v4().to_string());
                "same project"
            }
            "missing-id" => {
                mutate_binder("Identifier=", "Other=");
                "same project"
            }
            "missing-revision" => {
                mutate_binder("ModID=", "Other=");
                "structural revisions"
            }
            "hierarchy" => {
                mutate_binder("TrashFolder", "Folder");
                "hierarchy"
            }
            "ambiguous" => {
                fs::write(
                    fixture.package.join("Files/Docs/05.rtf"),
                    br"{\rtf1 duplicate}",
                )
                .unwrap();
                "Ambiguous"
            }
            "missing" => {
                mobile_file(&fixture, &list, format!("{member}\n{second}/notes.rtf"));
                "missing"
            }
            "checksum" => {
                mobile_file(
                    &fixture,
                    &list,
                    format!("{member}=0000000000000000000000000000000000000000"),
                );
                "failed verification"
            }
            "outside" => {
                mobile_file(&fixture, &list, "../outside.rtf");
                "invalid member list"
            }
            "unsupported" => {
                fs::write(
                    fixture.package.join("Files/Docs/5-companion.bin"),
                    "unsupported",
                )
                .unwrap();
                "Unsupported legacy payload"
            }
            "unsafe-desktop" => {
                fs::write(&fixture.first_body, b"invalid RTF").unwrap();
                "legacy content"
            }
            _ => unreachable!(),
        };
        let hashes = fixture.hashes();
        let ctx = egui::Context::default();
        for route in fixture.routes() {
            let (mut host, editor) = active_host(&fixture, &ctx);
            open_from_picker(&mut host, route, &ctx);
            assert_offer(&host, route);
            let (_, message) = host.root.mobile_open_prompt.as_ref().unwrap();
            assert!(message.contains(expected), "{fault}: {message}");
            host.root.resolve_mobile_open(false);
            editor.assert_preserved(&host.root, &ctx);
            assert!(host.children.is_empty());
            open_from_picker(&mut host, route, &ctx);
            host.root.resolve_mobile_open(true);
            let path = host
                .root
                .window
                .as_mut()
                .unwrap()
                .open_desktop_after_mobile
                .take()
                .unwrap();
            host.open_project(
                ViewportId::ROOT,
                OpenProject {
                    path,
                    template: None,
                },
                ProjectSource::DesktopAfterMobile,
                &ctx,
            );
            if matches!(fault, "unsafe-desktop" | "ambiguous") {
                assert!(host.children.is_empty());
                assert!(host.root.problem.is_some());
            } else {
                assert_desktop(&host.children[0].1.project, &fixture, "First marker.");
            }
            editor.assert_preserved(&host.root, &ctx);
            assert_eq!(fixture.hashes(), hashes);
        }
    }
}

#[test]
fn lmr_t06_open_and_review_controls() {
    lmf_t03_ordinary_and_cache_only_legacy_projects_open_normally();
    lmf_t04_legacy_mobile_review_preserves_editor_and_sources();
    lmf_t05_current_matching_and_divergent_revisions_apply();
}

mod annotations;
