use super::*;

const PROJECT: &str = "00000000-0000-4000-8000-000000000001";
const OTHER: &str = "00000000-0000-4000-8000-000000000002";
const FIRST: &str = "00000000-0000-4000-8000-000000000003";
const SECOND: &str = "00000000-0000-4000-8000-000000000004";
const ORPHAN: &str = "00000000-0000-4000-8000-000000000005";
const INVENTORY: &str = "00000000-0000-4000-8000-000000000006";

fn binder(id: &str, mobile: bool, inventory: bool) -> String {
    let first =
        format!("<BinderItem Type='Text' UUID='{FIRST}'><Title>Repeat</Title></BinderItem>");
    let second =
        format!("<BinderItem Type='Text' UUID='{SECOND}'><Title>Repeat</Title></BinderItem>");
    let inventory = if inventory {
        format!(" Checksums='{INVENTORY}'")
    } else {
        String::new()
    };
    let draft = if mobile {
        String::new()
    } else {
        format!("{first}{second}")
    };
    let research = if mobile { first } else { String::new() };
    format!(
        "<ScrivenerProject Version='2.0' Identifier='{id}' ModID='same'{inventory}>
            <Binder>
                <BinderItem Type='DraftFolder' UUID='00000000-0000-4000-8000-000000000010'><Title>Draft</Title><Children>{draft}</Children></BinderItem>
                <BinderItem Type='ResearchFolder' UUID='00000000-0000-4000-8000-000000000011'><Title>Research</Title><Children>{research}</Children></BinderItem>
                <BinderItem Type='TrashFolder' UUID='00000000-0000-4000-8000-000000000012'/>
            </Binder>
        </ScrivenerProject>"
    )
}

struct Package(PathBuf);

impl Package {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("scribbler-mpr-{}.scriv", Uuid::new_v4()));
        let package = Self(path);
        package.write(
            &format!("{}.scrivx", file_stem(&package.0)),
            binder(PROJECT, false, false),
        );
        package
    }

    fn write(&self, member: &str, bytes: impl AsRef<[u8]>) {
        let path = self.0.join(member);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn error(&self) -> String {
        match review_pending_mobile(&self.0) {
            Err(error) => error.to_string(),
            Ok(_) => panic!("expected a review error"),
        }
    }
}

impl Drop for Package {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn pending_mobile_review_keeps_sparse_values_and_placement_separate() {
    let package = Package::new();
    assert!(review_pending_mobile(&package.0).unwrap().is_none());
    package.write("Mobile/binder.mob", binder(PROJECT, true, false));
    package.write(&format!("Files/Data/{FIRST}/notes.rtf"), b"");
    package.write(
        &format!("Files/Data/{FIRST}/content.rtf"),
        br"{\rtf1 Desktop body}",
    );
    package.write(
        &format!("Mobile/Data/{FIRST}/content.rtf"),
        br"{\rtf1 Incoming body}",
    );
    package.write(&format!("Mobile/Data/{FIRST}/synopsis.txt"), b"");
    package.write(&format!("Mobile/Data/{ORPHAN}/synopsis.txt"), b"Unattached");
    let review = review_pending_mobile(&package.0).unwrap().unwrap();
    let changed = review
        .findings
        .iter()
        .find(|item| item.id.to_string() == FIRST)
        .unwrap();
    assert!(changed.rows.iter().any(|(field, desktop, incoming)| {
        *field == "Placement"
            && matches!(desktop, MobileValue::Present(value) if value.starts_with("Draft"))
            && matches!(incoming, MobileValue::Present(value) if value.starts_with("Research"))
    }));
    let row = |name| {
        changed
            .rows
            .iter()
            .find(|(field, _, _)| *field == name)
            .unwrap()
    };
    #[cfg(target_os = "macos")]
    assert!(matches!(
        row("Body"),
        (_, MobileValue::Present(desktop), MobileValue::Present(incoming))
            if desktop == "Desktop body" && incoming == "Incoming body"
    ));
    assert!(
        matches!(row("Notes"), (_, MobileValue::Present(text), MobileValue::Missing) if text.is_empty())
    );
    assert!(
        matches!(row("Synopsis"), (_, MobileValue::Missing, MobileValue::Present(text)) if text.is_empty())
    );
    let other = review
        .findings
        .iter()
        .find(|item| item.id.to_string() == SECOND)
        .unwrap();
    assert!(
        other
            .rows
            .iter()
            .all(|(field, _, _)| matches!(*field, "Placement" | "Title"))
    );
    assert_eq!(review.unattached, [Uuid::parse_str(ORPHAN).unwrap()]);
}

#[test]
fn pending_mobile_review_refuses_incomplete_unreadable_and_foreign_copies() {
    let package = Package::new();
    package.write("Mobile/binder.mob", binder(PROJECT, true, true));
    assert!(package.error().contains("inventory is missing"));
    package.write(
        &format!("Mobile/Data/{INVENTORY}.checksums"),
        format!("{FIRST}/synopsis.txt=da39a3ee5e6b4b0d3255bfef95601890afd80709"),
    );
    assert!(package.error().contains("declared item is missing"));
    package.write(&format!("Mobile/Data/{FIRST}/synopsis.txt"), b"Bad digest");
    assert!(package.error().contains("failed verification"));
    package.write(&format!("Mobile/Data/{FIRST}/synopsis.txt"), b"");
    assert!(review_pending_mobile(&package.0).unwrap().is_some());
    package.write("Mobile/binder.mob", b"<ScrivenerProject");
    assert!(package.error().contains("Binder could not be read"));
    package.write("Mobile/binder.mob", binder(OTHER, true, false));
    assert!(package.error().contains("belongs to a different project"));
}

impl Package {
    fn manifest(&self) -> PathBuf {
        self.0.join(format!("{}.scrivx", file_stem(&self.0)))
    }

    fn legacy() -> Self {
        let package = Self::new();
        let mut desktop = binder(PROJECT, false, false).replace("Version='2.0'", "Version='1.5'");
        for (id, number) in [
            ("00000000-0000-4000-8000-000000000010", 1),
            ("00000000-0000-4000-8000-000000000011", 2),
            ("00000000-0000-4000-8000-000000000012", 3),
            (FIRST, 4),
            (SECOND, 5),
        ] {
            desktop = desktop.replace(
                &format!("UUID='{id}'"),
                &format!("UUID='{id}' ID='{number}'"),
            );
        }
        fs::write(package.manifest(), desktop).unwrap();
        package.write("Files/Docs/4.rtf", br"{\rtf1 Desktop body}");
        package.write("Files/Docs/4_notes.rtf", br"{\rtf1 Desktop notes}");
        package.write("Files/Docs/4_synopsis.txt", b"\xef\xbb\xbfDesktop synopsis");
        package.write("Files/Docs/5.rtf", br"{\rtf1 Second body}");
        package
    }

    fn review_routes(&self) -> [PathBuf; 2] {
        [self.0.clone(), self.manifest()]
    }
}

fn finding<'a>(review: &'a MobilePendingReview, id: &str) -> &'a MobileFinding {
    let id = Uuid::parse_str(id).unwrap();
    review.findings.iter().find(|item| item.id == id).unwrap()
}

fn row<'a>(item: &'a MobileFinding, label: &str) -> (&'a MobileValue, &'a MobileValue) {
    let (_, desktop, incoming) = item
        .rows
        .iter()
        .find(|(name, _, _)| *name == label)
        .unwrap();
    (desktop, incoming)
}

#[test]
#[cfg(target_os = "macos")]
fn lmpr_t01_legacy_review_maps_numbered_payloads_by_stable_item_identity() {
    let package = Package::legacy();
    let incoming = binder(PROJECT, true, false)
        .replace("<Title>Repeat</Title>", "<Title>Renamed</Title>")
        .replace(
            "</Children></BinderItem>\n                <BinderItem Type='TrashFolder'",
            &format!("<BinderItem Type='Text' UUID='{ORPHAN}'><Title>Incoming only</Title></BinderItem></Children></BinderItem>\n                <BinderItem Type='TrashFolder'"),
        );
    package.write("Mobile/binder.mob", incoming);
    package.write(
        &format!("Mobile/Data/{FIRST}/content.rtf"),
        br"{\rtf1 Mobile body}",
    );
    package.write(
        &format!("Mobile/Data/{FIRST}/notes.rtf"),
        br"{\rtf1 Mobile notes}",
    );
    package.write(
        &format!("Mobile/Data/{FIRST}/synopsis.txt"),
        "Mobile synopsis",
    );
    for source in package.review_routes() {
        let review = review_pending_mobile(&source).unwrap().unwrap();
        let first = finding(&review, FIRST);
        for (label, expected_before, expected_after) in [
            ("Title", "Repeat", "Renamed"),
            ("Body", "Desktop body", "Mobile body"),
            ("Notes", "Desktop notes", "Mobile notes"),
            ("Synopsis", "Desktop synopsis", "Mobile synopsis"),
        ] {
            assert!(
                matches!(row(first, label),
                (MobileValue::Present(before), MobileValue::Present(after)) if before == expected_before && after == expected_after),
                "{label}"
            );
        }
        assert!(matches!(row(first, "Placement"),
            (MobileValue::Present(before), MobileValue::Present(after))
                if before.starts_with("Draft") && after.starts_with("Research")
                    && before.ends_with("position 1") && after.ends_with("position 1")));
        assert!(matches!(row(finding(&review, SECOND), "Body"),
            (MobileValue::Present(before), MobileValue::Missing) if before == "Second body"));
        assert!(matches!(row(finding(&review, ORPHAN), "Title"),
            (MobileValue::Missing, MobileValue::Present(after)) if after == "Incoming only"));
    }
}

#[test]
fn lmpr_t02_legacy_review_distinguishes_sparse_empty_unreadable_and_unattached() {
    let package = Package::legacy();
    let desktop = fs::read_to_string(package.manifest()).unwrap();
    package.write(
        "Mobile/binder.mob",
        desktop.replace("Version='1.5'", "Version='2.0'"),
    );
    package.write(
        &format!("Mobile/Data/{FIRST}/content.rtf"),
        "unreadable as RTF",
    );
    package.write(&format!("Mobile/Data/{FIRST}/synopsis.txt"), b"");
    package.write(
        &format!("Mobile/Data/{ORPHAN}/notes.rtf"),
        br"{\rtf1 Unattached}",
    );
    package.write("Files/Docs/4_synopsis.txt", [0xff, 0xfe, b'A', 0]);
    let review = review_pending_mobile(&package.0).unwrap().unwrap();
    let first = finding(&review, FIRST);
    assert!(matches!(row(first, "Body").1, MobileValue::Unreadable));
    assert!(matches!(row(first, "Notes").1, MobileValue::Missing));
    assert!(matches!(row(first, "Synopsis"),
        (MobileValue::Unreadable, MobileValue::Present(value)) if value.is_empty()));
    assert_eq!(review.findings.len(), 1);
    assert_eq!(review.unattached, [Uuid::parse_str(ORPHAN).unwrap()]);
}

#[test]
fn lmpr_t03_legacy_review_rejects_unsafe_or_inconsistent_transfers_and_retries() {
    let package = Package::legacy();
    let valid = binder(PROJECT, true, true);
    let inventory = format!("Mobile/Data/{INVENTORY}.checksums");
    let payload = format!("Mobile/Data/{FIRST}/synopsis.txt");
    let record = format!("{FIRST}/synopsis.txt");
    let assert_error = |expected: &str| {
        for source in package.review_routes() {
            let error = review_pending_mobile(&source)
                .err()
                .expect("review was not refused");
            assert!(error.to_string().contains(expected), "{error}");
        }
    };
    package.write("Mobile/binder.mob", valid.replace("TrashFolder", "Text"));
    assert_error("invalid Binder hierarchy");
    package.write("Mobile/binder.mob", binder(OTHER, true, false));
    assert_error("belongs to a different project");
    package.write(
        "Mobile/binder.mob",
        valid.replace("Version='2.0'", "Version='1.5'"),
    );
    assert_error("does not support reviewing");
    package.write("Mobile/binder.mob", &valid);
    package.write(&inventory, "../outside.txt");
    assert_error("invalid member list");
    package.write(&inventory, &record);
    assert_error("declared item is missing");
    package.write(&payload, [0xff]);
    assert_error("declared item could not be read");
    package.write(
        &inventory,
        format!("{record}=da39a3ee5e6b4b0d3255bfef95601890afd80709"),
    );
    assert_error("failed verification");
    #[cfg(unix)]
    {
        let path = package.0.join(&payload);
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(package.manifest(), &path).unwrap();
        assert_error("symbolic link");
        fs::remove_file(path).unwrap();
    }
    package.write(&payload, b"");
    for source in package.review_routes() {
        assert!(review_pending_mobile(&source).unwrap().is_some());
    }
}

#[test]
#[cfg(target_os = "macos")]
fn lmpr_t05_sparse_legacy_review_does_not_authorize_open_and_current_review_still_works() {
    let package = Package::legacy();
    package.write("Mobile/binder.mob", binder(PROJECT, true, false));
    package.write(&format!("Mobile/Data/{FIRST}/synopsis.txt"), b"");
    for source in package.review_routes() {
        let review = review_pending_mobile(&source).unwrap().unwrap();
        assert!(matches!(row(finding(&review, FIRST), "Synopsis"),
            (MobileValue::Present(before), MobileValue::Present(after))
                if before == "Desktop synopsis" && after.is_empty()));
        let err = open_scrivener_with_warnings(&source)
            .err()
            .expect("Open applied sparse transfer");
        assert!(
            err.to_string().contains("no recorded transfer inventory"),
            "{err}"
        );
        let desktop = open_scrivener_desktop_with_warnings(&source).unwrap();
        assert_eq!(
            desktop
                .project
                .get(Uuid::parse_str(FIRST).unwrap())
                .unwrap()
                .synopsis
                .as_deref(),
            Some("Desktop synopsis")
        );
        assert!(
            desktop
                .project
                .get(Uuid::parse_str(SECOND).unwrap())
                .is_some()
        );
    }
    pending_mobile_review_keeps_sparse_values_and_placement_separate();
}
