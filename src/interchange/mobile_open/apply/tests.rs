use super::*;

const PROJECT: &str = "00000000-0000-4000-8000-000000000001";
const DRAFT: &str = "00000000-0000-4000-8000-000000000002";
const RESEARCH: &str = "00000000-0000-4000-8000-000000000003";
const TRASH: &str = "00000000-0000-4000-8000-000000000004";
const FIRST: &str = "00000000-0000-4000-8000-000000000005";
const SECOND: &str = "00000000-0000-4000-8000-000000000006";
const THIRD: &str = "00000000-0000-4000-8000-000000000007";
const INVENTORY: &str = "00000000-0000-4000-8000-000000000008";
const REMOVED: &str = "00000000-0000-4000-8000-000000000009";

struct Package {
    base: PathBuf,
    root: PathBuf,
}

impl Package {
    fn new() -> Self {
        let base = std::env::temp_dir().join(format!("scribbler-mobile-apply-{}", Uuid::new_v4()));
        let root = base.join("Witness.scriv");
        let package = Self { base, root };
        package.write(
            "Witness.scrivx",
            binder(
                PROJECT,
                "ModID='shared'",
                &[FIRST, SECOND, REMOVED],
                &[],
                false,
            ),
        );
        package.write(
            &format!("Files/Data/{FIRST}/content.rtf"),
            br"{\rtf1 Desktop first}",
        );
        package.write(
            &format!("Files/Data/{FIRST}/content.styles"),
            b"prior styles",
        );
        package.write(
            &format!("Files/Data/{FIRST}/notes.rtf"),
            br"{\rtf1 Desktop notes}",
        );
        package.write(
            &format!("Files/Data/{FIRST}/synopsis.txt"),
            b"Desktop synopsis",
        );
        package.write(&format!("Files/Data/{FIRST}/content.jpg"), b"old image");
        package.write(
            &format!("Files/Data/{SECOND}/content.rtf"),
            br"{\rtf1 Second sparse}",
        );
        package.write(
            &format!("Files/Data/{SECOND}/content.png"),
            b"retained image",
        );
        package
    }

    fn write(&self, member: &str, contents: impl AsRef<[u8]>) {
        let path = self.root.join(member);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn incoming(&self, inventory: bool) {
        self.write(
            "Mobile/binder.mob",
            binder(
                PROJECT,
                "ModID='shared'",
                &[THIRD, SECOND],
                &[FIRST],
                inventory,
            ),
        );
    }

    fn inventory(&self, contents: impl AsRef<[u8]>) {
        self.write(&format!("Mobile/Data/{INVENTORY}.checksums"), contents);
    }

    fn manifest(&self) -> PathBuf {
        self.root.join("Witness.scrivx")
    }

    fn error(&self) -> io::Error {
        match open_scrivener_with_warnings(&self.root) {
            Err(error) => error,
            Ok(_) => panic!("expected Open to stop"),
        }
    }

    fn snapshot(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn collect(root: &Path, path: &Path, members: &mut BTreeMap<PathBuf, Vec<u8>>) {
            if path.is_dir() {
                for entry in path.read_dir().unwrap() {
                    collect(root, &entry.unwrap().path(), members);
                }
            } else {
                members.insert(
                    path.strip_prefix(root).unwrap().to_owned(),
                    fs::read(path).unwrap(),
                );
            }
        }
        let mut members = BTreeMap::new();
        collect(&self.root, &self.root, &mut members);
        members
    }
}

impl Drop for Package {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.base).unwrap();
    }
}

fn binder(
    identity: &str,
    revision: &str,
    draft: &[&str],
    research: &[&str],
    inventory: bool,
) -> String {
    let inventory = if inventory {
        format!("Checksums='{INVENTORY}'")
    } else {
        String::new()
    };
    let items = |ids: &[&str]| {
        ids.iter()
            .map(|id| {
                format!(
                    "<BinderItem UUID='{id}' Type='Text'><Title>Same title</Title></BinderItem>"
                )
            })
            .collect::<String>()
    };
    format!(
        "<ScrivenerProject Version='2.0' Identifier='{identity}' {revision} {inventory}>
            <Binder>
                <BinderItem UUID='{DRAFT}' Type='DraftFolder'><Children>{}</Children></BinderItem>
                <BinderItem UUID='{RESEARCH}' Type='ResearchFolder'><Children>{}</Children></BinderItem>
                <BinderItem UUID='{TRASH}' Type='TrashFolder'/>
            </Binder>
        </ScrivenerProject>",
        items(draft),
        items(research),
    )
}

fn id(value: &str) -> Uuid {
    Uuid::parse_str(value).unwrap()
}

#[test]
fn applies_by_identity_with_sparse_desktop_content_and_saves_separately() {
    let package = Package::new();
    package.incoming(true);
    package.write(
        &format!("Mobile/Data/{FIRST}/content.rtf"),
        br"{\rtf1 \b Mobile\b0 first}",
    );
    package.write(&format!("Mobile/Data/{FIRST}/content.png"), b"new image");
    package.write(
        &format!("Mobile/Data/{THIRD}/synopsis.txt"),
        b"Added on mobile",
    );
    package.inventory(format!(
        "{FIRST}/content.rtf\n{FIRST}/content.png\n{THIRD}/synopsis.txt"
    ));
    let original = package.snapshot();
    for selection in [&package.root, &package.manifest()] {
        let project = open_scrivener_with_warnings(selection).unwrap().project;
        let order = |parent| {
            project
                .get(id(parent))
                .unwrap()
                .children
                .iter()
                .map(|item| item.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(order(DRAFT), [id(THIRD), id(SECOND)]);
        assert_eq!(order(RESEARCH), [id(FIRST)]);
        assert!(project.get(id(REMOVED)).is_none());
        let changed = project.get(id(FIRST)).unwrap();
        assert!(changed.text.contains("Mobile"));
        assert!(changed.rich_text.is_some());
        assert!(changed.notes.is_none());
        assert!(changed.synopsis.is_none());
        for omitted in ["content.styles", "content.jpg"] {
            assert!(
                !changed
                    .attachments
                    .iter()
                    .any(|attachment| attachment.name == omitted)
            );
        }
        let media = changed
            .attachments
            .iter()
            .find(|file| file.name == "content.png")
            .unwrap();
        assert_eq!(STANDARD.decode(&media.data_base64).unwrap(), b"new image");
        let sparse = project.get(id(SECOND)).unwrap();
        assert_eq!(sparse.text, "Second sparse");
        assert!(
            sparse
                .attachments
                .iter()
                .any(|attachment| attachment.name == "content.png")
        );
        assert_eq!(
            project.get(id(THIRD)).unwrap().synopsis.as_deref(),
            Some("Added on mobile")
        );
        let output = package.base.join("Converted.scribbler");
        project.write(&output).unwrap();
        let reopened = Project::read(output).unwrap();
        assert_eq!(reopened.items, project.items);
    }
    let ordinary = import_scrivener(&package.root).unwrap();
    assert!(ordinary.get(id(REMOVED)).is_some());
    assert_eq!(ordinary.get(id(FIRST)).unwrap().text, "Desktop first");
    assert_eq!(package.snapshot(), original);
}

#[test]
fn incomplete_or_undeclared_members_offer_verified_desktop_only_open() {
    let package = Package::new();
    package.incoming(true);
    let assert_fallback = |message| {
        let original = package.snapshot();
        let error = package.error();
        assert!(can_open_desktop_after_mobile_error(&error));
        assert!(error.to_string().contains(message), "{error}");
        let desktop = open_scrivener_desktop_with_warnings(&package.root)
            .unwrap()
            .project;
        assert_eq!(desktop.get(id(FIRST)).unwrap().text, "Desktop first");
        assert!(desktop.get(id(REMOVED)).is_some());
        assert!(desktop.get(id(THIRD)).is_none());
        assert_eq!(package.snapshot(), original);
    };
    assert_fallback("inventory is missing");
    package.inventory(format!(
        "{FIRST}/synopsis.txt=da39a3ee5e6b4b0d3255bfef95601890afd80709"
    ));
    assert_fallback("declared item is missing");
    package.write(
        &format!("Mobile/Data/{FIRST}/synopsis.txt"),
        b"changed bytes",
    );
    assert_fallback("failed verification");
    package.write(&format!("Mobile/Data/{FIRST}/synopsis.txt"), b"");
    package.write(
        &format!("Mobile/Data/{THIRD}/synopsis.txt"),
        b"Undeclared new item",
    );
    assert_fallback("does not declare an incoming item file");
    package.inventory(format!(
        "{FIRST}/synopsis.txt=da39a3ee5e6b4b0d3255bfef95601890afd80709\n{THIRD}/synopsis.txt"
    ));
    let applied = open_scrivener_with_warnings(&package.root).unwrap().project;
    let cleared = applied.get(id(FIRST)).unwrap();
    assert!(cleared.text.is_empty());
    assert!(cleared.notes.is_none());
    assert_eq!(cleared.synopsis.as_deref(), Some(""));
    assert!(
        cleared
            .attachments
            .iter()
            .any(|file| file.name == "content.jpg")
    );
}

#[test]
fn revision_and_empty_inventory_guards_preserve_desktop_data() {
    let package = Package::new();
    package.incoming(false);
    assert!(
        package
            .error()
            .to_string()
            .contains("no recorded transfer inventory")
    );
    package.incoming(true);
    package.inventory("");
    assert!(
        package
            .error()
            .to_string()
            .contains("cannot authorize removals")
    );
    package.write(
        "Mobile/binder.mob",
        binder(
            PROJECT,
            "SyncID='shared'",
            &[SECOND, REMOVED],
            &[FIRST],
            true,
        ),
    );
    fs::create_dir_all(package.root.join(format!("Mobile/Data/{FIRST}"))).unwrap();
    let rearranged = open_scrivener_with_warnings(&package.root).unwrap().project;
    assert_eq!(
        rearranged.get(id(RESEARCH)).unwrap().children[0].id,
        id(FIRST)
    );
    assert_eq!(
        rearranged.get(id(FIRST)).unwrap().notes.as_deref(),
        Some("Desktop notes")
    );
    package.write(&format!("Mobile/Data/{FIRST}/synopsis.txt"), b"");
    assert!(
        package
            .error()
            .to_string()
            .contains("does not declare an incoming item file")
    );
    for revision in ["", "ModID='' SyncID='shared'"] {
        package.write(
            "Mobile/binder.mob",
            binder(PROJECT, revision, &[FIRST, SECOND], &[], true),
        );
        assert!(package.error().to_string().contains("structural revisions"));
    }
    package.write(
        "Mobile/binder.mob",
        binder(SECOND, "ModID='shared'", &[FIRST], &[], true),
    );
    assert!(
        package
            .error()
            .to_string()
            .contains("does not identify the same project")
    );
    for unreadable in [
        "<ScrivenerProject",
        "<ScrivenerProject><Binder/></ScrivenerProject>",
    ] {
        package.write("Mobile/binder.mob", unreadable);
        let error = package.error();
        assert!(error.to_string().contains("Binder could not be read"));
        assert!(!can_open_desktop_after_mobile_error(&error));
    }
}

#[test]
fn unsupported_only_item_payload_cannot_clear_existing_content() {
    let package = Package::new();
    package.incoming(true);
    package.write(
        &format!("Mobile/Data/{FIRST}/unhandled.txt"),
        b"Unrelated bytes",
    );
    package.inventory(format!("{FIRST}/unhandled.txt"));
    let applied = open_scrivener_with_warnings(&package.root).unwrap().project;
    let item = applied.get(id(FIRST)).unwrap();
    assert_eq!(item.text, "Desktop first");
    assert_eq!(item.notes.as_deref(), Some("Desktop notes"));
    assert_eq!(item.synopsis.as_deref(), Some("Desktop synopsis"));
}

#[test]
fn snapshot_preference_captures_prior_formatted_body_only_for_changed_group() {
    let package = Package::new();
    package.incoming(true);
    package.write(
        &format!("Files/Data/{FIRST}/content.rtf"),
        br"{\rtf1 \b Previous body\b0}",
    );
    package.write(
        &format!("Mobile/Data/{FIRST}/content.rtf"),
        br"{\rtf1 New body}",
    );
    package.inventory(format!("{FIRST}/content.rtf"));
    let original = package.snapshot();
    for enabled in [false, true] {
        let project = open_scrivener_with_mobile_snapshots(&package.root, enabled)
            .unwrap()
            .project;
        let item = project.get(id(FIRST)).unwrap();
        assert_eq!(item.text, "New body");
        assert_eq!(item.text_snapshots.len(), usize::from(enabled));
        if let Some(snapshot) = item.text_snapshots.first() {
            assert_eq!(snapshot.title, "Mobile Sync");
            assert_eq!(snapshot.text, "Previous body");
            assert!(snapshot.rich_text.is_some());
        }
    }
    assert_eq!(package.snapshot(), original);
    package.write(
        &format!("Mobile/Data/{FIRST}/content.rtf"),
        br"{\rtf1 \b Previous body\b0}",
    );
    package.write(
        &format!("Mobile/Data/{FIRST}/content.styles"),
        b"prior styles",
    );
    package.write(
        &format!("Mobile/Data/{FIRST}/synopsis.txt"),
        b"Only the synopsis changed",
    );
    package.inventory(format!(
        "{FIRST}/content.rtf
{FIRST}/content.styles
{FIRST}/synopsis.txt"
    ));
    let project = open_scrivener_with_mobile_snapshots(&package.root, true)
        .unwrap()
        .project;
    let item = project.get(id(FIRST)).unwrap();
    assert_eq!(item.text, "Previous body");
    assert_eq!(item.synopsis.as_deref(), Some("Only the synopsis changed"));
    assert!(item.text_snapshots.is_empty());
}

#[test]
fn changed_linked_notes_and_styles_replace_group_and_snapshot_previous_annotations() {
    let package = Package::new();
    package.incoming(true);
    let note_id = Uuid::new_v4();
    let body = format!(
        r#"{{\rtf1\ansi {{\field{{\*\fldinst HYPERLINK "scrivcmt://{note_id}"}}{{\fldrslt {{\b Body}}}}}}}}"#,
    );
    let notes = |text| {
        format!(
            r#"<Comments><Comment ID="{note_id}"><![CDATA[{{\rtf1\ansi {text}}}]]></Comment></Comments>"#,
        )
    };
    package.write(&format!("Files/Data/{FIRST}/content.rtf"), &body);
    package.write(
        &format!("Files/Data/{FIRST}/content.comments"),
        notes("Desktop annotation"),
    );
    package.write(&format!("Mobile/Data/{FIRST}/content.rtf"), body);
    package.write(
        &format!("Mobile/Data/{FIRST}/content.comments"),
        notes("Mobile annotation"),
    );
    package.write(
        &format!("Mobile/Data/{FIRST}/content.styles"),
        b"mobile companion styles",
    );
    package.inventory(format!(
        "{FIRST}/content.rtf\n{FIRST}/content.comments\n{FIRST}/content.styles"
    ));

    let original = package.snapshot();
    let project = open_scrivener_with_mobile_snapshots(&package.root, true)
        .unwrap()
        .project;
    let item = project.get(id(FIRST)).unwrap();
    let annotation = &item.rich_text.as_ref().unwrap().annotations()[0];
    assert_eq!(annotation.body, "Mobile annotation");
    assert_eq!(item.text_snapshots.len(), 1);
    let prior = &item.text_snapshots[0];
    assert_eq!(
        prior.rich_text.as_ref().unwrap().annotations()[0].body,
        "Desktop annotation"
    );
    let styles = item
        .attachments
        .iter()
        .find(|attachment| attachment.name == "content.styles")
        .unwrap();
    assert_eq!(
        STANDARD.decode(&styles.data_base64).unwrap(),
        b"mobile companion styles"
    );
    assert_eq!(package.snapshot(), original);
}
