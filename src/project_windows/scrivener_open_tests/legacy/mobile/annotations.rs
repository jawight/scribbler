use super::*;
use scribbler::{project::Item, rich_text::AnnotationKind};

const COMMENT: &str = "00000000-0000-4000-8000-000000000001";
const FOOTNOTE: &str = "00000000-0000-4000-8000-000000000002";
const LEFT: &str = "Café, here!";
const RIGHT: &str = "source?";

fn anchor(id: &str, label: &str) -> String {
    format!(r#"{{\field{{\*\fldinst HYPERLINK "scrivcmt://{id}"}}{{\fldrslt {label}}}}}"#)
}

fn body(suffix: &str) -> String {
    let comment = anchor(COMMENT, r"{\b Caf\u233?}, here!");
    let footnote = anchor(FOOTNOTE, RIGHT);
    format!(r"{{\rtf1\ansi\uc1 \u-10179?\u-8704? {comment} / {footnote}{suffix}}}")
}

fn comments(comment: &str) -> String {
    format!(
        r#"<Comments><Comment ID="{COMMENT}" Author="Writer"><![CDATA[{{\rtf1\ansi {{\b {comment}}}}}]]></Comment><Comment ID="{FOOTNOTE}" Footnote="Yes" Number="3"><![CDATA[{{\rtf1\ansi Citation}}]]></Comment></Comments>"#
    )
}

fn historical(comment: &str) -> String {
    format!(
        r#"<Links Version="1.0" Anchor="RTF"><CommentsAndFootnotes><Comment ID="{COMMENT}" Author="Writer"><Range>3,11</Range><RTF><![CDATA[{{\rtf1\ansi {{\b {comment}}}}}]]></RTF></Comment><Comment ID="{FOOTNOTE}" IsFootnote="Yes" FootnoteNumber="3"><Range>17,7</Range><RTF><![CDATA[{{\rtf1\ansi Citation}}]]></RTF></Comment></CommentsAndFootnotes></Links>"#
    )
}

fn desktop(fixture: &LegacyFixture, number: u64, historical_format: bool, comment: &str) {
    let path = fixture.package.join(format!("Files/Docs/{number}.rtf"));
    fs::write(&path, body("")).unwrap();
    if historical_format {
        fs::write(path.with_extension("links"), historical(comment)).unwrap();
    } else {
        fs::write(path.with_extension("comments"), comments(comment)).unwrap();
    }
}

fn dated(fixture: &LegacyFixture) {
    let manifest = fs::read_to_string(&fixture.manifest).unwrap();
    fs::write(
        &fixture.manifest,
        manifest.replace(
            r#"Type="Text">"#,
            r#"Type="Text" Modified="2025-01-01T00:00:00Z">"#,
        ),
    )
    .unwrap();
}

fn verified(fixture: &LegacyFixture, inventory: Uuid, fields: &[(Uuid, &str, &str)]) {
    let mut records = Vec::new();
    for &(id, name, value) in fields {
        let path = format!("{id}/{name}");
        let source = mobile_file(fixture, &path, value);
        let digest = std::process::Command::new("/usr/bin/openssl")
            .args(["dgst", "-sha1", "-binary"])
            .arg(source)
            .output()
            .unwrap();
        assert!(digest.status.success());
        let hex: String = digest
            .stdout
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        records.push(format!("{path}={hex}"));
    }
    mobile_file(
        fixture,
        &format!("{inventory}.checksums"),
        records.join("\n"),
    );
}

fn assert_notes(item: &Item, comment_body: &str) {
    assert_group(&item.text, item.rich_text.as_ref().unwrap(), comment_body);
}

fn assert_group(text: &str, rich: &scribbler::rich_text::RichText, comment_body: &str) {
    let [comment, footnote] = rich.annotations() else {
        panic!("expected two linked notes");
    };
    assert_eq!(comment.kind, AnnotationKind::Comment);
    assert_eq!(&text[comment.range.clone()], LEFT);
    assert!(rich.format_at(comment.range.start).bold);
    assert_eq!(comment.body, comment_body);
    let details = comment.comment_details.as_ref().unwrap();
    assert_eq!(details.author, "Writer");
    assert!(details.emphasis[0].format.bold);
    assert_eq!(footnote.kind, AnnotationKind::Footnote);
    assert_eq!(&text[footnote.range.clone()], RIGHT);
    assert_eq!(footnote.body, "Citation");
    assert_eq!(footnote.footnote_number, Some(3));
}

fn open_and_reopen(fixture: &LegacyFixture, inspect: impl Fn(&Project)) {
    let hashes = fixture.hashes();
    let ctx = egui::Context::default();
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
        inspect(&host.root.project);
        assert_eq!(fixture.hashes(), hashes);
        let output = fixture
            .directory
            .join(format!("Annotations-{index}.scbr"));
        assert!(
            host.root
                .save_project_with_destination(false, MANUAL, |_| Some(output.clone()))
        );
        inspect(&Project::read(&output).unwrap());
        assert_eq!(fixture.hashes(), hashes);
    }
}

#[test]
fn lamr_t01_matching_companion_only_change_snapshots_prior_group() {
    let fixture = LegacyFixture::ordinary();
    let first = fixture.ids[5];
    desktop(&fixture, 6, false, "Prior");
    let inventory = eligible_legacy(&fixture, false, |tree| tree);
    verified(
        &fixture,
        inventory,
        &[(first, "content.comments", &comments("Incoming"))],
    );
    open_and_reopen(&fixture, |project| {
        let item = project.get(first).unwrap();
        assert_notes(item, "Incoming");
        let [existing, mobile] = item.text_snapshots.as_slice() else {
            panic!("expected existing and Mobile Sync snapshots");
        };
        assert_eq!(existing.title, "Earlier draft");
        assert_eq!(mobile.title, "Mobile Sync");
        assert_eq!(mobile.text, item.text);
        assert_group(&mobile.text, mobile.rich_text.as_ref().unwrap(), "Prior");
    });
}

#[test]
fn lamr_t02_sparse_notes_and_synopsis_leave_annotated_body_intact() {
    for divergent in [false, true] {
        let fixture = LegacyFixture::ordinary();
        let first = fixture.ids[4];
        let second = fixture.ids[5];
        desktop(&fixture, 5, false, "First");
        desktop(&fixture, 6, true, "Second");
        let inventory = eligible_legacy(&fixture, divergent, |tree| tree);
        verified(
            &fixture,
            inventory,
            &[
                (first, "notes.rtf", r"{\rtf1\ansi Standalone}"),
                (second, "synopsis.txt", "Outline"),
            ],
        );
        open_and_reopen(&fixture, |project| {
            let first = project.get(first).unwrap();
            let second = project.get(second).unwrap();
            assert_notes(first, "First");
            assert_notes(second, "Second");
            assert_eq!(first.notes.as_deref(), Some("Standalone"));
            assert_eq!(second.synopsis.as_deref(), Some("Outline"));
            assert!(first.text_snapshots.is_empty());
            assert_eq!(second.text_snapshots.len(), 1);
        });
    }
}

#[test]
fn lamr_t03_only_verified_replacement_clears_linked_notes() {
    let fixture = LegacyFixture::ordinary();
    let id = fixture.ids[4];
    desktop(&fixture, 5, true, "Prior");
    let inventory = eligible_legacy(&fixture, false, |tree| tree);
    let clear = r"{\rtf1\ansi\uc1 \u-10179?\u-8704? {\b Caf\u233?}, here! / source?}";
    verified(
        &fixture,
        inventory,
        &[
            (id, "content.rtf", clear),
            (id, "content.comments", "<Comments/>"),
        ],
    );
    open_and_reopen(&fixture, |project| {
        let item = project.get(id).unwrap();
        assert_eq!(item.text, format!("😀 {LEFT} / {RIGHT}"));
        assert!(item.rich_text.as_ref().unwrap().annotations().is_empty());
        assert_group(
            &item.text_snapshots[0].text,
            item.text_snapshots[0].rich_text.as_ref().unwrap(),
            "Prior",
        );
    });
    let historical_member = format!("{id}/content.links");
    let path = mobile_file(&fixture, &historical_member, historical("Incoming"));
    let hashes = fixture.hashes();
    for route in fixture.routes() {
        let error = scribbler::interchange::open_scrivener_with_warnings(route)
            .err()
            .unwrap();
        assert!(
            error.to_string().contains("only in desktop data"),
            "{error}"
        );
        assert_eq!(fixture.hashes(), hashes);
    }
    fs::remove_file(path).unwrap();

    let comments_member = format!("{id}/content.comments");
    let inventory_member = format!("{inventory}.checksums");
    mobile_file(
        &fixture,
        &inventory_member,
        format!("{id}/content.rtf\n{comments_member}={:040}", 0),
    );
    let hashes = fixture.hashes();
    for route in fixture.routes() {
        let error = scribbler::interchange::open_scrivener_with_warnings(route)
            .err()
            .unwrap();
        assert!(error.to_string().contains("failed verification"), "{error}");
        assert_eq!(fixture.hashes(), hashes);
    }
    fs::remove_file(
        fixture
            .package
            .join("Mobile/Data")
            .join(id.to_string())
            .join("content.comments"),
    )
    .unwrap();
    verified(&fixture, inventory, &[(id, "content.rtf", clear)]);
    let hashes = fixture.hashes();
    for route in fixture.routes() {
        let error = scribbler::interchange::open_scrivener_with_warnings(route)
            .err()
            .unwrap();
        assert!(
            error
                .to_string()
                .contains("no verified linked-note companion"),
            "{error}"
        );
        assert_eq!(fixture.hashes(), hashes);
    }
    fs::remove_file(
        fixture
            .package
            .join("Mobile/Data")
            .join(id.to_string())
            .join("content.rtf"),
    )
    .unwrap();
    for route in fixture.routes() {
        let error = scribbler::interchange::open_scrivener_with_warnings(route)
            .err()
            .unwrap();
        assert!(
            error.to_string().contains("declared item is missing"),
            "{error}"
        );
    }
    verified(
        &fixture,
        inventory,
        &[(id, "synopsis.txt", "Outside body scope")],
    );
    for route in fixture.routes() {
        let hashes = fixture.hashes();
        let import = scribbler::interchange::open_scrivener_with_warnings(route).unwrap();
        assert_notes(import.project.get(id).unwrap(), "Prior");
        assert_eq!(fixture.hashes(), hashes);
    }
}

#[test]
fn lamr_t04_equivalent_numbered_and_range_based_notes_keep_item_history() {
    for divergent in [false, true] {
        let fixture = LegacyFixture::ordinary();
        let first = fixture.ids[4];
        let second = fixture.ids[5];
        desktop(&fixture, 5, false, "First");
        desktop(&fixture, 6, true, "Second");
        // The historical file has no hyperlink fields. Its saved UTF-16 ranges
        // are measured against this exact manuscript.
        fs::write(
            fixture.package.join("Files/Docs/6.rtf"),
            r"{\rtf1\ansi\uc1 \u-10179?\u-8704? {\b Caf\u233?}, here! / source?}",
        )
        .unwrap();
        let inventory = eligible_legacy(&fixture, divergent, |tree| tree);
        verified(
            &fixture,
            inventory,
            &[
                (first, "content.rtf", &body("")),
                (first, "content.comments", &comments("First")),
                (second, "content.rtf", &body("")),
                (second, "content.comments", &comments("Second")),
            ],
        );
        open_and_reopen(&fixture, |project| {
            let first = project.get(first).unwrap();
            let second = project.get(second).unwrap();
            assert_eq!(first.title, second.title);
            assert_notes(first, "First");
            assert_notes(second, "Second");
            assert!(first.text_snapshots.is_empty());
            assert_eq!(second.text_snapshots.len(), 1);
            assert_eq!(second.text_snapshots[0].title, "Earlier draft");
        });
    }
}

#[test]
fn lamr_t05_divergent_field_selection_and_conflict_keep_paired_annotations() {
    let fixture = LegacyFixture::ordinary();
    let resolved = fixture.ids[4];
    let conflict = fixture.ids[5];
    dated(&fixture);
    desktop(&fixture, 5, true, "Retained");
    desktop(&fixture, 6, false, "Desktop");
    let inventory = eligible_legacy(&fixture, true, |tree| tree);
    verified(
        &fixture,
        inventory,
        &[
            (resolved, "content.rtf", &body(" Extended.")),
            (resolved, "content.comments", &comments("Retained")),
            (conflict, "content.comments", &comments("Mobile")),
        ],
    );
    open_and_reopen(&fixture, |project| {
        let resolved = project.get(resolved).unwrap();
        assert!(resolved.text.ends_with(" Extended."));
        assert_notes(resolved, "Retained");
        let state = project.organization_state.as_ref().unwrap();
        assert!(state.bookmarks_for(Some(resolved.id)).next().is_none());
        let original = project.get(conflict).unwrap();
        let ReferenceTarget::Item(copy_id) =
            state.bookmarks_for(Some(conflict)).next().unwrap().target
        else {
            panic!("missing counterpart bookmark");
        };
        let copy = project.get(copy_id).unwrap();
        assert_eq!(original.text, copy.text);
        assert!(copy.title.ends_with(" (Conflicted Copy)"));
        assert_eq!(
            state.bookmarks_for(Some(copy_id)).next().unwrap().target,
            ReferenceTarget::Item(conflict)
        );
        let body = &original.rich_text.as_ref().unwrap().annotations()[0].body;
        let other = if body == "Desktop" {
            "Mobile"
        } else {
            "Desktop"
        };
        assert_notes(original, body);
        assert_notes(copy, other);
        assert_ne!(body, other);
        assert_eq!(original.text_snapshots[0].title, "Earlier draft");
        assert!(copy.text_snapshots.is_empty());
    });
}

#[test]
fn lamr_t06_ambiguous_or_unreadable_companions_allow_cancel_and_desktop_only() {
    for contradictory in [false, true] {
        let fixture = LegacyFixture::ordinary();
        let first = fixture.ids[4];
        desktop(&fixture, 5, false, "Desktop");
        fs::write(
            fixture.first_body.with_extension("links"),
            if contradictory {
                historical("Contradiction")
            } else {
                "<Links".into()
            },
        )
        .unwrap();
        let inventory = eligible_legacy(&fixture, contradictory, |tree| tree);
        verified(
            &fixture,
            inventory,
            &[(first, "synopsis.txt", "Still pending")],
        );
        let hashes = fixture.hashes();
        let ctx = egui::Context::default();
        for route in fixture.routes() {
            let (mut host, editor) = active_host(&fixture, &ctx);
            open_from_picker(&mut host, route, &ctx);
            assert_offer(&host, route);
            assert!(
                host.root
                    .mobile_open_prompt
                    .as_ref()
                    .unwrap()
                    .1
                    .contains("linked notes")
            );
            host.root.resolve_mobile_open(false);
            assert!(host.children.is_empty());
            editor.assert_preserved(&host.root, &ctx);
            assert_eq!(fixture.hashes(), hashes);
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
            let [(_, imported)] = host.children.as_slice() else {
                panic!("expected independent desktop workspace");
            };
            assert!(format!("{:?}", imported.problem).contains("Incomplete import"));
            assert!(imported.project.get(first).unwrap().synopsis.is_none());
            editor.assert_preserved(&host.root, &ctx);
            assert_eq!(fixture.hashes(), hashes);
        }
    }
}
