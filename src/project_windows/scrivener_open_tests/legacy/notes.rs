use super::*;

fn populate(fixture: &LegacyFixture, absent_second_synopsis: bool) {
    let docs = fixture.first_body.parent().unwrap();
    fs::write(docs.join("5_synopsis.txt"), "First résumé 🐦").unwrap();
    if !absent_second_synopsis {
        fs::write(docs.join("6_synopsis.txt"), "Second 東京").unwrap();
    }
    fs::write(
        docs.join("5_notes.rtf"),
        format!(
            r#"{{\rtf1\ansi\uc1 {{\b Caf\u233?}} {{\field{{\*\fldinst HYPERLINK "scrivlnk://{}"}}{{\fldrslt target}}}}}}"#,
            fixture.ids[5]
        ),
    )
    .unwrap();
    fs::write(
        docs.join("6_notes.rtf"),
        br"{\rtf1\ansi\uc1 {\i Second \u26481?\u20140?}}",
    )
    .unwrap();
}

fn check_fields(
    fixture: &LegacyFixture,
    workspace: &mut Workspace,
    ctx: &egui::Context,
    absent_second_synopsis: bool,
) {
    let first = workspace.project.get(fixture.ids[4]).unwrap();
    let second = workspace.project.get(fixture.ids[5]).unwrap();
    assert_eq!(first.title, second.title);
    assert_eq!(first.text, "First marker.");
    assert_eq!(second.text, "Second marker. First Second");
    assert_eq!(first.notes.as_deref(), Some("Café target"));
    assert_eq!(second.notes.as_deref(), Some("Second 東京"));
    assert_eq!(first.synopsis.as_deref(), Some("First résumé 🐦"));
    assert_eq!(
        second.synopsis.as_deref(),
        (!absent_second_synopsis).then_some("Second 東京")
    );
    let bold = first
        .note_formats()
        .iter()
        .find(|span| span.format.bold)
        .unwrap();
    assert_eq!(&first.notes.as_ref().unwrap()[bold.range.clone()], "Café");
    assert!(second.note_formats().iter().any(|span| span.format.italic));
    let [link] = first.note_links() else {
        panic!("expected one Notes link")
    };
    assert_eq!(&first.notes.as_ref().unwrap()[link.range.clone()], "target");
    assert_eq!(link.target, ReferenceTarget::Item(fixture.ids[5]));
    assert!(workspace.open_editor_link(ctx, link.target.clone(), false));
    assert_eq!(workspace.selected, Some(fixture.ids[5]));
}

#[test]
fn llo_t06_populated_legacy_inspector_fields_survive_native_reopen() {
    let ctx = egui::Context::default();
    for absent in [false, true] {
        let fixture = LegacyFixture::ordinary();
        populate(&fixture, absent);
        let before = fixture.hashes();
        for (trial, path) in fixture.routes().into_iter().enumerate() {
            let mut host = startup_host();
            open_from_picker(&mut host, path, &ctx);
            assert!(host.root.problem.is_none(), "{:?}", host.root.problem);
            check_fields(&fixture, &mut host.root, &ctx, absent);
            let destination = fixture.directory.join(format!("Notes-{trial}.scbr"));
            assert!(
                host.root
                    .save_project_with_destination(false, MANUAL, |_| Some(destination.clone()))
            );
            assert!(host.root.close_project(&ctx, ViewportId::ROOT));
            open(&mut host, &destination, &ctx);
            check_fields(&fixture, &mut host.root, &ctx, absent);
            assert_eq!(fixture.hashes(), before);
        }
    }
}

#[test]
fn llo_t07_invalid_legacy_inspector_payloads_preserve_source_and_pending_workspace() {
    let ctx = egui::Context::default();
    for (name, data, expected) in [
        (
            "5_notes.rtf",
            br"{\rtf1 unterminated".as_slice(),
            "legacy Notes",
        ),
        ("5_synopsis.txt", &[0xff, 0xfe, b'A', 0], "legacy Synopsis"),
    ] {
        let fixture = LegacyFixture::ordinary();
        populate(&fixture, false);
        fs::write(fixture.first_body.with_file_name(name), data).unwrap();
        let before = fixture.hashes();
        let native = fixture.directory.join("Pending.scbr");
        Project::new("Pending").write(&native).unwrap();
        let native_bytes = fs::read(&native).unwrap();
        let mut workspace = Workspace::blank();
        workspace.open_project_at(native.clone());
        let selected = workspace.selected.unwrap();
        workspace.project.get_mut(selected).unwrap().text = "Unsaved marker".into();
        workspace.edited();
        let mut host = ProjectWindows::new(workspace);
        for path in fixture.routes() {
            open_from_picker(&mut host, path, &ctx);
            let error = host.root.problem.take().unwrap();
            assert!(error.contains(expected), "{error}");
            assert!(host.children.is_empty());
            assert!(host.root.dirty());
            assert_eq!(
                host.root.project.get(selected).unwrap().text,
                "Unsaved marker"
            );
            assert_eq!(fs::read(&native).unwrap(), native_bytes);
            assert_eq!(fixture.hashes(), before);
        }
    }
}

#[test]
fn llo_t06_unsupported_legacy_note_companions_warn_without_losing_supported_notes() {
    let fixture = LegacyFixture::ordinary();
    populate(&fixture, false);
    fs::write(
        fixture.first_body.with_file_name("5_notes.styles"),
        "Unverified styles",
    )
    .unwrap();
    fs::create_dir(fixture.first_body.with_file_name("5_notes.rtfd")).unwrap();
    let ctx = egui::Context::default();
    let mut host = startup_host();
    open_from_picker(&mut host, &fixture.package, &ctx);
    let warning = host.root.problem.take().unwrap();
    assert!(
        warning.contains("Incomplete import")
            && warning.contains("5_notes.styles")
            && warning.contains("5_notes.rtfd"),
        "{warning}"
    );
    check_fields(&fixture, &mut host.root, &ctx, false);
}
