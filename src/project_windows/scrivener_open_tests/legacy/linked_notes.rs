use super::*;
use scribbler::rich_text::{AnnotationKind, TextColor};

const NOTE_ID: &str = "00000000-0000-4000-8000-000000000001";
const WEB: &str = "https://example.com/ordinary";

fn link(address: &str, text: &str) -> String {
    format!(r#"{{\field{{\*\fldinst HYPERLINK "{address}"}}{{\fldrslt {text}}}}}"#)
}

fn anchor(id: &str, text: &str) -> String {
    link(&format!("scrivcmt://{id}"), text)
}

fn current(id: &str, attributes: &str, body: &str) -> String {
    format!(r#"<Comment ID="{id}" {attributes}><![CDATA[{{\rtf1\ansi {body}}}]]></Comment>"#)
}

fn record(attributes: &str, range: &str, body: &str) -> String {
    format!(
        r#"<Comment {attributes}><Range>{range}</Range><RTF><![CDATA[{{\rtf1\ansi {body}}}]]></RTF></Comment>"#
    )
}

fn legacy(fixture: &LegacyFixture, number: u64, manuscript: &str, records: &str) {
    let docs = fixture.package.join("Files/Docs");
    fs::write(
        docs.join(format!("{number}.rtf")),
        format!(r"{{\rtf1\ansi {manuscript}}}"),
    )
    .unwrap();
    fs::write(docs.join(format!("{number}.links")), format!(r#"<Links Version="1.0" Anchor="RTF"><CommentsAndFootnotes>{records}</CommentsAndFootnotes></Links>"#)).unwrap();
}

fn comments(fixture: &LegacyFixture, records: &str) {
    fs::write(
        fixture.first_body.with_extension("comments"),
        format!("<Comments>{records}</Comments>"),
    )
    .unwrap();
}

fn reopen(host: &mut ProjectWindows, ctx: &egui::Context, path: &Path) {
    assert!(
        host.root
            .save_project_with_destination(false, MANUAL, |_| Some(path.to_owned()))
    );
    assert!(host.root.close_project(ctx, ViewportId::ROOT));
    open(host, path, ctx);
}

#[test]
fn lln_t01_routes_exact_unicode_ranges_and_duplicate_titles() {
    let fixture = LegacyFixture::ordinary();
    let stable = link(&format!("scrivlnk://{}", fixture.ids[5]), "other");
    let braced =
        r#"{\field{\*\fldinst{HYPERLINK "scrivcmt://historical-id"}}{\fldrslt {\b caf\u233?!}}}"#;
    let manuscript = format!(
        r"\u-10179?\u-8704? caf\u233?! {braced} foot {} {stable}",
        link(WEB, "web"),
    );
    // 😀 takes two UTF-16 units. The hyperlink wins over a stale range
    // pointing at the first café! The range-only footnote starts at 15.
    let historical = record(
        r#"ID="historical-id" IsFootnote="No""#,
        "3,5",
        "First comment.",
    ) + &record(r#"IsFootnote="Yes""#, "15,4", "First footnote.");
    legacy(&fixture, 5, &manuscript, &historical);
    legacy(
        &fixture,
        6,
        &format!(
            "{} {}",
            anchor("historical-id", "second"),
            anchor("foot-id", "source")
        ),
        &(record(r#"ID="historical-id""#, "0,6", "Second comment.")
            + &record(
                r#"ID="foot-id" IsFootnote="Yes""#,
                "7,6",
                "Second footnote.",
            )),
    );
    let ctx = egui::Context::default();
    for path in fixture.routes() {
        let mut host = startup_host();
        open_from_picker(&mut host, path, &ctx);
        assert!(host.root.problem.is_none(), "{:?}", host.root.problem);
        let first = host.root.project.get(fixture.ids[4]).unwrap();
        let second = host.root.project.get(fixture.ids[5]).unwrap();
        assert_eq!(first.title, second.title);
        assert_eq!(first.text, "😀 café! café! foot web other");
        for (item, expected) in [(first, ["café!", "foot"]), (second, ["second", "source"])] {
            let rich = item.rich_text.as_ref().unwrap();
            let [comment, footnote] = rich.annotations() else {
                panic!("expected two notes")
            };
            assert_eq!(comment.kind, AnnotationKind::Comment);
            assert_eq!(footnote.kind, AnnotationKind::Footnote);
            assert_eq!(&item.text[comment.range.clone()], expected[0]);
            assert_eq!(&item.text[footnote.range.clone()], expected[1]);
        }
        let rich = first.rich_text.as_ref().unwrap();
        assert_eq!(
            rich.annotations()[0].range.start,
            first.text.rfind("café!").unwrap()
        );
        assert!(rich.format_at(rich.annotations()[0].range.start).bold);
        assert_eq!(rich.annotations()[0].body, "First comment.");
        assert_eq!(
            second.rich_text.as_ref().unwrap().annotations()[0].body,
            "Second comment."
        );
        let [external, stable] = rich.links() else {
            panic!("expected two links")
        };
        assert_eq!(external.target, ReferenceTarget::External(WEB.into()));
        let stable = stable.clone();
        assert!(
            host.root
                .open_text_link(&ctx, fixture.ids[4], stable, false)
        );
        assert_eq!(host.root.selected, Some(fixture.ids[5]));
    }
}

#[test]
fn lln_t02_rich_bodies_metadata_standalone_notes_and_reopen() {
    let fixture = LegacyFixture::ordinary();
    let manuscript = format!(
        "{} {} {}",
        anchor(NOTE_ID, "comment"),
        anchor("foot-id", "foot"),
        anchor("optional", "plain")
    );
    let stable_link = link(&format!("scrivlnk://{}", fixture.ids[5]), "target");
    let footnote = record(
        r#"ID="foot-id" IsFootnote="Yes" FootnoteNumber="7""#,
        "8,4",
        "citation",
    );
    let optional = record(r#"ID="optional""#, "13,5", "no metadata");
    legacy(&fixture, 5, &manuscript, &(footnote + &optional));
    let rich_body = format!(r"Caf\u233?\par {{\i emphasis}}\line {{\b bold}} {stable_link}");
    comments(
        &fixture,
        &current(
            NOTE_ID,
            r#"Author="R. &amp; Q." Color="0.25 0.5 0.75""#,
            &rich_body,
        ),
    );
    fs::write(
        fixture.package.join("Files/Docs/5_notes.rtf"),
        format!(r"{{\rtf1\ansi {{\b Standalone}} {stable_link}}}"),
    )
    .unwrap();
    fs::write(
        fixture.package.join("Files/Docs/5_synopsis.txt"),
        "Synopsis",
    )
    .unwrap();
    let ctx = egui::Context::default();
    for (trial, path) in fixture.routes().into_iter().enumerate() {
        let mut host = startup_host();
        open_from_picker(&mut host, path, &ctx);
        // The Inspector model cannot store body links, so the importer reports this loss.
        assert!(
            host.root
                .problem
                .as_ref()
                .is_some_and(|p| format!("{p:?}").contains("Incomplete import"))
        );
        let output = fixture
            .directory
            .join(format!("Metadata-{trial}.scbr"));
        for phase in 0..2 {
            let item = host.root.project.get(fixture.ids[4]).unwrap();
            assert_eq!(item.notes.as_deref(), Some("Standalone target"));
            assert_eq!(item.synopsis.as_deref(), Some("Synopsis"));
            assert_eq!(
                item.note_links()[0].target,
                ReferenceTarget::Item(fixture.ids[5])
            );
            assert!(item.note_snapshot().formatting().unwrap().format_at(0).bold);
            let [comment, footnote, optional] = item.rich_text.as_ref().unwrap().annotations()
            else {
                panic!("expected manuscript notes only");
            };
            assert_eq!(comment.body, "Café\nemphasis\nbold target");
            assert_eq!(comment.color, Some(TextColor::rgb(64, 128, 191)));
            let details = comment.comment_details.as_ref().unwrap();
            assert_eq!(details.author, "R. & Q.");
            assert!(
                details
                    .emphasis
                    .iter()
                    .any(|span| span.format.italic
                        && &comment.body[span.range.clone()] == "emphasis")
            );
            assert_eq!(footnote.footnote_number, Some(7));
            assert_eq!(optional.comment_details, None);
            assert_eq!(optional.color, None);
            if phase == 0 {
                reopen(&mut host, &ctx, &output);
            }
        }
    }
}

#[test]
fn lln_t03_damaged_associations_remain_independent() {
    let fixture = LegacyFixture::ordinary();
    let ctx = egui::Context::default();
    let positive = current(NOTE_ID, "", "valid body");
    let cases = [
        (String::new(), record(r#"ID="orphan""#, "99,4", "orphan")),
        (anchor("orphan", "Orphan"), String::new()),
        (
            anchor("dup", "Duplicate"),
            record(r#"ID="dup""#, "10,9", "one") + &record(r#"ID="dup""#, "10,9", "two"),
        ),
        (String::new(), record("", "1,2", "surrogate boundary")),
        (
            format!("{} {}", anchor("repeat", "one"), anchor("repeat", "two")),
            record(r#"ID="repeat""#, "3,5", "ambiguous anchor"),
        ),
        (
            String::new(),
            r#"<Comment ID="malformed"><Range>3,5</Range><RTF>not RTF</RTF></Comment>"#.to_owned(),
        ),
        (
            String::new(),
            record(&format!(r#"ID="{NOTE_ID}""#), "3,5", "contradiction"),
        ),
    ];
    for (case, (broken_field, broken_note)) in cases.into_iter().enumerate() {
        let manuscript = format!(
            r"\u-10179?\u-8704? {} {} {broken_field}",
            anchor(NOTE_ID, "Good!"),
            link(WEB, "web")
        );
        legacy(&fixture, 5, &manuscript, &broken_note);
        comments(&fixture, &positive);
        for path in fixture.routes() {
            let mut host = startup_host();
            open_from_picker(&mut host, path, &ctx);
            assert!(
                host.root
                    .problem
                    .as_ref()
                    .is_some_and(|p| format!("{p:?}").contains("Incomplete import")),
                "{case}: {:?}",
                host.root.problem
            );
            let item = host.root.project.get(fixture.ids[4]).unwrap();
            assert!(item.text.starts_with("😀 Good! web"));
            let rich = item.rich_text.as_ref().unwrap();
            assert_eq!(
                rich.links()[0].target,
                ReferenceTarget::External(WEB.into())
            );
            if case == 6 {
                assert!(rich.annotations().is_empty());
            } else {
                let [note] = rich.annotations() else {
                    panic!("expected only valid note for case {case}")
                };
                assert_eq!(note.body, "valid body");
                assert_eq!(&item.text[note.range.clone()], "Good!");
            }
        }
    }
}

#[test]
fn lln_t04_equivalent_companions_deduplicate_through_native_reopen() {
    let fixture = LegacyFixture::ordinary();
    let manuscript = format!("{} separate", anchor(NOTE_ID, "Same!"));
    let historical = record(&format!(r#"ID="{NOTE_ID}""#), "0,5", "identical")
        + &record(r#"IsFootnote="Yes""#, "6,8", "independent");
    legacy(&fixture, 5, &manuscript, &historical);
    comments(&fixture, &current(NOTE_ID, "", "identical"));
    let ctx = egui::Context::default();
    for (trial, path) in fixture.routes().into_iter().enumerate() {
        let mut host = startup_host();
        open_from_picker(&mut host, path, &ctx);
        assert!(host.root.problem.is_none(), "{:?}", host.root.problem);
        let output = fixture
            .directory
            .join(format!("Coexistence-{trial}.scbr"));
        for phase in 0..2 {
            let item = host.root.project.get(fixture.ids[4]).unwrap();
            let [first, second] = item.rich_text.as_ref().unwrap().annotations() else {
                panic!("expected one equivalent note and one independent note");
            };
            assert_eq!(
                (&item.text[first.range.clone()], first.body.as_str()),
                ("Same!", "identical")
            );
            assert_eq!(
                (&item.text[second.range.clone()], second.body.as_str()),
                ("separate", "independent")
            );
            if phase == 0 {
                reopen(&mut host, &ctx, &output);
            }
        }
    }
}

#[test]
fn lln_t05_separate_import_edit_preserves_source_and_pending_native_edit() {
    let fixture = LegacyFixture::ordinary();
    legacy(&fixture, 5, "Source text", &record("", "0,6", "Original"));
    let source_before = fixture.hashes();
    let native_path = fixture.directory.join("Native.scbr");
    Project::new("Native").write(&native_path).unwrap();
    let native_before = fs::read(&native_path).unwrap();
    let ctx = egui::Context::default();
    let mut root = Workspace::blank();
    root.open_project_at(native_path.clone());
    let pending = root.selected.unwrap();
    root.project.get_mut(pending).unwrap().text = "Pending".into();
    root.edited();
    let mut host = ProjectWindows::new(root);
    for path in fixture.routes() {
        open_from_picker(&mut host, path, &ctx);
    }
    let id = fixture.ids[4];
    assert_eq!(host.children.len(), 2);
    let workspace = &mut host.children[0].1;
    let rich = workspace
        .project
        .get_mut(id)
        .unwrap()
        .rich_text
        .as_mut()
        .unwrap();
    let note = rich.annotations()[0].id;
    rich.annotation_mut(note).unwrap().set_body("Edited".into());
    workspace.edited();
    let copy = fixture.directory.join("Copy.scbr");
    assert!(workspace.save_project_with_destination(false, MANUAL, |_| Some(copy.clone())));
    let mut reopened = startup_host();
    open(&mut reopened, &copy, &ctx);
    let body = |workspace: &Workspace| {
        workspace
            .project
            .get(id)
            .unwrap()
            .rich_text
            .as_ref()
            .unwrap()
            .annotations()[0]
            .body
            .clone()
    };
    assert_eq!(body(&reopened.root), "Edited");
    assert_eq!(body(&host.children[1].1), "Original");
    assert!(host.root.dirty());
    assert_eq!(host.root.project.get(pending).unwrap().text, "Pending");
    assert_eq!(fixture.hashes(), source_before);
    assert_eq!(fs::read(native_path).unwrap(), native_before);
}
