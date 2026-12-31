use super::*;

const BODY: &[u8] = br"{\rtf1\ansi \b Bold\b0  body witness}";
const BODY_SHA1: &str = "4b7a7af44339592ddec0c98fabc10d8098d39ca0";
const NOTES: &[u8] = br"{\rtf1\ansi Notes witness}";
const NOTES_SHA1: &str = "1ecb219f060aaf2b42ddb4fa4c98396cd1241b94";

struct Package {
    directory: PathBuf,
    root: PathBuf,
    identity: Uuid,
    first: Uuid,
    second: Uuid,
    inventory_id: Uuid,
}

impl Package {
    fn new(stub: bool) -> Self {
        let directory =
            std::env::temp_dir().join(format!("scribbler-mobile-open-{}", Uuid::new_v4()));
        let package = Self {
            root: directory.join("Device.scriv"),
            directory,
            identity: Uuid::new_v4(),
            first: Uuid::new_v4(),
            second: Uuid::new_v4(),
            inventory_id: Uuid::new_v4(),
        };
        fs::create_dir_all(package.data().join(package.first.to_string())).unwrap();
        fs::create_dir_all(package.data().join(package.second.to_string())).unwrap();
        if stub {
            fs::write(
                package.root.join("Device.scrivx"),
                "<ScrivenerProject MobileStub='Yes'/>",
            )
            .unwrap();
        }
        fs::write(package.body(), BODY).unwrap();
        fs::write(package.notes(), NOTES).unwrap();
        fs::write(
            package
                .data()
                .join(package.second.to_string())
                .join("content.rtf"),
            br"{\rtf1 Second item}",
        )
        .unwrap();
        package
    }

    fn xml(&self, version: &str, inventory: bool) -> String {
        let checksums = if inventory {
            format!(" Checksums='{}'", self.inventory_id)
        } else {
            String::new()
        };
        format!(
            "<ScrivenerProject Version='{version}' Identifier='{}'{checksums}>
                <Binder>
                    <BinderItem Type='DraftFolder' UUID='{}'>
                        <Title>Writing</Title>
                        <Children>
                            <BinderItem Type='Folder' UUID='{}'>
                                <Title>Notebook</Title>
                                <Children>
                                    <BinderItem Type='Text' UUID='{}'><Title>First</Title></BinderItem>
                                    <BinderItem Type='Text' UUID='{}'><Title>Second</Title></BinderItem>
                                </Children>
                            </BinderItem>
                        </Children>
                    </BinderItem>
                    <BinderItem Type='ResearchFolder' UUID='{}'/>
                    <BinderItem Type='TrashFolder' UUID='{}'/>
                </Binder>
            </ScrivenerProject>",
            self.identity,
            Uuid::new_v4(),
            Uuid::new_v4(),
            self.first,
            self.second,
            Uuid::new_v4(),
            Uuid::new_v4(),
        )
    }

    fn data(&self) -> PathBuf {
        self.root.join("Mobile/Data")
    }

    fn body(&self) -> PathBuf {
        self.data().join(self.first.to_string()).join("content.rtf")
    }

    fn notes(&self) -> PathBuf {
        self.data().join(self.first.to_string()).join("notes.rtf")
    }

    fn binder(&self) -> PathBuf {
        self.root.join("Mobile/binder.mob")
    }

    fn inventory(&self) -> PathBuf {
        self.data().join(format!("{}.checksums", self.inventory_id))
    }

    fn write_inventory(&self, content: &str) {
        fs::write(self.inventory(), content).unwrap();
        fs::write(self.binder(), self.xml("2.0", true)).unwrap();
    }

    fn complete_inventory(&self) -> String {
        format!(
            "{first}/content.rtf={BODY_SHA1}\r\n{first}/notes.rtf={NOTES_SHA1}\n{second}/content.rtf",
            first = self.first,
            second = self.second
        )
    }

    fn open(&self) -> io::Result<Project> {
        open_scrivener_with_warnings(&self.root).map(|import| import.project)
    }

    fn error(&self) -> String {
        self.open().unwrap_err().to_string()
    }

    fn snapshot(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn collect(path: &Path, bytes: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for entry in fs::read_dir(path).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    collect(&path, bytes);
                } else {
                    bytes.insert(path.clone(), fs::read(&path).unwrap());
                }
            }
        }

        let mut bytes = BTreeMap::new();
        collect(&self.root, &mut bytes);
        bytes
    }
}

impl Drop for Package {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.directory).unwrap();
    }
}

#[test]
fn mobile_open_checks_inventory_and_preserves_source_for_stub_and_mobile_only() {
    for (stub, empty_files) in [(false, false), (true, false), (false, true)] {
        let package = Package::new(stub);
        if empty_files {
            fs::create_dir(package.root.join("Files")).unwrap();
        }
        package.write_inventory(&package.complete_inventory());
        let before = package.snapshot();
        let project = package.open().unwrap();
        assert_eq!(project.id, package.identity);
        let folder = &project.items[0].children[0];
        assert_eq!(folder.title, "Notebook");
        assert_eq!(
            folder
                .children
                .iter()
                .map(|item| item.id)
                .collect::<Vec<_>>(),
            [package.first, package.second]
        );
        let first = &folder.children[0];
        assert_eq!(first.text, "Bold body witness");
        assert_eq!(first.notes.as_deref(), Some("Notes witness"));
        #[cfg(target_os = "macos")]
        assert!(
            first
                .rich_text
                .as_ref()
                .is_some_and(|rich| !rich.spans().is_empty())
        );
        assert_eq!(folder.children[1].text, "Second item");

        let destination = package.directory.join("Converted.scbr");
        project.write_new(&destination).unwrap();
        let reopened = Project::read(destination).unwrap();
        assert_eq!(reopened.id, project.id);
        assert_eq!(reopened.items, project.items);
        assert_eq!(package.snapshot(), before);
        if empty_files {
            assert_eq!(fs::read_dir(package.root.join("Files")).unwrap().count(), 0);
        }
    }
}

#[test]
fn mobile_open_accepts_absent_inventory_and_existence_only_records() {
    let package = Package::new(true);
    fs::write(package.binder(), package.xml("2.0", false)).unwrap();
    let before = package.snapshot();
    assert_eq!(package.open().unwrap().id, package.identity);
    assert_eq!(package.snapshot(), before);

    for suffix in ["", "="] {
        package.write_inventory(&format!("{}/content.rtf{suffix}", package.first));
        let before = package.snapshot();
        assert_eq!(package.open().unwrap().id, package.identity);
        assert_eq!(package.snapshot(), before);
    }
}

#[test]
fn mobile_open_refuses_incomplete_transfer_and_retries_corrected_copy() {
    let package = Package::new(true);
    fs::write(package.binder(), package.xml("2.0", true)).unwrap();
    let missing_inventory = package.snapshot();
    assert!(
        package
            .error()
            .contains("declared transfer inventory is missing")
    );
    assert_eq!(package.snapshot(), missing_inventory);
    package.write_inventory(&package.complete_inventory());
    assert_eq!(package.open().unwrap().id, package.identity);

    fs::remove_file(package.notes()).unwrap();
    let incomplete = package.snapshot();
    assert!(package.error().contains("declared item is missing"));
    assert_eq!(package.snapshot(), incomplete);
    fs::write(package.notes(), NOTES).unwrap();
    assert_eq!(package.open().unwrap().id, package.identity);

    fs::write(package.notes(), b"Changed after inventory").unwrap();
    let inconsistent = package.snapshot();
    assert!(package.error().contains("failed verification"));
    assert_eq!(package.snapshot(), inconsistent);

    fs::write(package.notes(), NOTES).unwrap();
    assert_eq!(package.open().unwrap().id, package.identity);
}

#[test]
fn mobile_open_distinguishes_binder_errors_and_refuses_unsafe_inventory_paths() {
    let package = Package::new(true);
    assert!(package.error().contains("mobile project Binder is missing"));

    for invalid in [
        "<ScrivenerProject",
        "<ScrivenerProject Identifier='25cb1dfe-b05a-459e-b315-7389d4701a2f'><Binder/></ScrivenerProject>",
    ] {
        fs::write(package.binder(), invalid).unwrap();
        assert!(
            package
                .error()
                .contains("mobile project Binder could not be read")
        );
    }

    for invalid in ["../binder.mob", "/etc/passwd", "nested/../content.rtf"] {
        package.write_inventory(invalid);
        assert!(package.error().contains("invalid member list"));
    }

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(package.body(), package.data().join("alias")).unwrap();
        package.write_inventory("alias");
        assert!(package.error().contains("symbolic link"));
    }
}

#[test]
fn mobile_open_keeps_desktop_precedence_and_rejects_newer_projects() {
    let package = Package::new(false);
    package.write_inventory(&package.complete_inventory());
    assert_eq!(package.open().unwrap().id, package.identity);

    let desktop_id = Uuid::new_v4();
    let desktop = package
        .xml("2.0", false)
        .replace(&package.identity.to_string(), &desktop_id.to_string());
    fs::create_dir_all(package.root.join("Files/Data")).unwrap();
    let manifest = package.root.join("Device.scrivx");
    fs::write(&manifest, &desktop).unwrap();
    let error = package.open().unwrap_err();
    assert!(apply::can_open_desktop_after_mobile_error(&error));
    assert!(
        error
            .to_string()
            .contains("does not identify the same project")
    );
    let chosen = open_scrivener_desktop_with_warnings(&package.root)
        .unwrap()
        .project;
    assert_eq!(chosen.id, desktop_id);
    assert_eq!(chosen.get(package.first).unwrap().text, "");

    fs::write(&manifest, desktop.replace("Version='2.0'", "Version='3.0'")).unwrap();
    assert!(package.error().contains("manifest version is unsupported"));
    fs::write(
        &manifest,
        format!("<ScrivenerProject Identifier='{desktop_id}' Version='2.0'><Binder>"),
    )
    .unwrap();
    assert!(package.error().contains("Invalid project XML"));

    let member = package.directory.join("Device.scrivx");
    fs::write(&member, desktop).unwrap();
    let archive = package.root.join("Files/binder.autosave");
    assert!(
        Command::new("/usr/bin/zip")
            .args(["-q", "-j"])
            .arg(&archive)
            .arg(&member)
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(package.open().unwrap().id, desktop_id);
    fs::remove_file(archive).unwrap();
    fs::remove_file(&manifest).unwrap();
    assert!(package.error().contains("Missing project manifest"));

    fs::write(&manifest, "<ScrivenerProject MobileStub='Yes'/>").unwrap();
    fs::write(package.root.join("Files/version.txt"), "24").unwrap();
    assert!(package.error().contains("manifest version is unsupported"));
    fs::remove_file(package.root.join("Files/version.txt")).unwrap();

    fs::write(
        &manifest,
        format!("<ScrivenerProject MobileStub='Yes' Identifier='{desktop_id}'/>"),
    )
    .unwrap();
    assert!(package.error().contains("belongs to a different project"));
    fs::write(&manifest, "<ScrivenerProject MobileStub='Yes'/>").unwrap();

    fs::write(package.binder(), package.xml("3.0", false)).unwrap();
    assert!(
        package
            .error()
            .contains("mobile project manifest version is unsupported")
    );
}
