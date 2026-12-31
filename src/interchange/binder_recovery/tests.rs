use super::*;

fn binder_item(id: Uuid, kind: &str, title: &str, children: &str) -> String {
    format!(
        "<BinderItem UUID='{id}' Type='{kind}'><Title>{title}</Title><Children>{children}</Children></BinderItem>"
    )
}

struct Package {
    directory: PathBuf,
    root: PathBuf,
    project: Uuid,
    draft: Uuid,
    research: Uuid,
    trash: Uuid,
    first: Uuid,
    second: Uuid,
}

impl Package {
    fn new() -> Self {
        let directory =
            std::env::temp_dir().join(format!("scribbler-binder-open-{}", Uuid::new_v4()));
        let root = directory.join("Witness.scriv");
        fs::create_dir_all(root.join("Files/Data")).unwrap();
        Self {
            directory,
            root,
            project: Uuid::new_v4(),
            draft: Uuid::new_v4(),
            research: Uuid::new_v4(),
            trash: Uuid::new_v4(),
            first: Uuid::new_v4(),
            second: Uuid::new_v4(),
        }
    }

    fn manifest(&self) -> PathBuf {
        self.root.join("Witness.scrivx")
    }

    fn xml(&self, title: &str, version: &str, project: Uuid) -> String {
        let content = binder_item(self.first, "Text", title, "");
        let nested = binder_item(self.second, "Folder", "Nested", &content);
        let draft = binder_item(self.draft, "DraftFolder", "Writing", &nested);
        let research = binder_item(self.research, "ResearchFolder", "Research", "");
        let trash = binder_item(self.trash, "TrashFolder", "Trash", "");
        format!(
            "<ScrivenerProject Identifier='{project}' Version='{version}'><Binder>{draft}{research}{trash}</Binder></ScrivenerProject>"
        )
    }

    fn corrupt_primary(&self) {
        fs::write(
            self.manifest(),
            format!(
                "<?xml version='1.0'?><ScrivenerProject Identifier='{}' Version='2.0' LastEditor='truncated",
                self.project
            ),
        ).unwrap();
    }

    fn archive(&self, file: &str, xml: &str) {
        let member = self.directory.join("Witness.scrivx");
        fs::write(&member, xml).unwrap();
        let output = Command::new("/usr/bin/zip")
            .args(["-q", "-j"])
            .arg(self.root.join("Files").join(file))
            .arg(member)
            .output()
            .unwrap();
        assert!(output.status.success(), "{:?}", output);
    }

    fn payload(&self, id: Uuid, extension: &str, bytes: &[u8]) {
        let location = self.root.join("Files/Data").join(id.to_string());
        fs::create_dir_all(&location).unwrap();
        fs::write(location.join(format!("content.{extension}")), bytes).unwrap();
    }

    fn bytes(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn collect(root: &Path, directory: &Path, result: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for entry in fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    collect(root, &path, result);
                } else {
                    result.insert(
                        path.strip_prefix(root).unwrap().into(),
                        fs::read(path).unwrap(),
                    );
                }
            }
        }
        let mut bytes = BTreeMap::new();
        collect(&self.root, &self.root, &mut bytes);
        bytes
    }
}

impl Drop for Package {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.directory).unwrap();
    }
}

#[test]
fn binder_open_recovery_primary_precedence_and_autosave_over_newer_backup() {
    let package = Package::new();
    package.payload(package.first, "rtf", br"{\rtf1 Readable body}");
    fs::write(package.root.join("Files/version.txt"), "23").unwrap();
    fs::write(
        package.manifest(),
        package.xml("Primary", "2.0", package.project),
    )
    .unwrap();
    package.archive(
        "binder.autosave",
        &package.xml("Autosave", "2.0", package.project),
    );
    package.archive(
        "binder.backup",
        &package.xml("Backup", "2.0", package.project),
    );
    let before = package.bytes();
    let ordinary = open_scrivener_with_warnings(&package.root).unwrap();
    assert!(!ordinary.binder_recovered);
    assert_eq!(
        ordinary.project.get(package.first).unwrap().title,
        "Primary"
    );
    assert_eq!(package.bytes(), before);

    package.corrupt_primary();
    let before = package.bytes();
    let recovered = open_scrivener_with_warnings(&package.manifest()).unwrap();
    let project = recovered.project;
    assert!(recovered.binder_recovered);
    assert!(recovered.warnings[0].contains("autosave"));
    assert_eq!(project.id, package.project);
    assert_eq!(
        project
            .items
            .iter()
            .map(|item| (item.id, item.kind))
            .collect::<Vec<_>>(),
        vec![
            (package.draft, Kind::Draft),
            (package.research, Kind::Research),
            (package.trash, Kind::Trash)
        ]
    );
    assert_eq!(project.items[0].children[0].id, package.second);
    assert_eq!(project.items[0].children[0].children[0].id, package.first);
    let item = project.get(package.first).unwrap();
    assert_eq!(item.title, "Autosave");
    assert_eq!(item.text.trim(), "Readable body");
    assert_eq!(package.bytes(), before);
    assert!(import_scrivener_with_warnings(&package.root).is_err());
}

#[test]
fn binder_open_recovery_backup_restores_orphans_and_saves_separately() {
    let package = Package::new();
    package.corrupt_primary();
    fs::write(package.root.join("Files/binder.autosave"), "invalid ZIP").unwrap();
    package.archive(
        "binder.backup",
        &package.xml("Saved item", "2.0", package.project),
    );
    // Distinct occurrences with byte-identical payloads both survive.
    let orphan_ids = [Uuid::new_v4(), Uuid::new_v4()];
    for id in orphan_ids {
        package.payload(id, "txt", b"Orphan text");
    }
    let before = package.bytes();
    let recovered = open_scrivener_with_warnings(&package.root).unwrap();
    assert!(recovered.warnings[0].contains("backup"));
    assert!(
        recovered
            .warnings
            .iter()
            .any(|warning| warning.contains("Saved item") && warning.contains("unavailable"))
    );
    let project = recovered.project;
    assert_eq!(project.get(package.first).unwrap().title, "Saved item");
    let group = project.items.last().unwrap();
    assert_eq!(group.title, "Recovered Files");
    assert_eq!(group.children.len(), 2);
    assert_ne!(group.children[0].id, group.children[1].id);
    for orphan in &group.children {
        assert!(!orphan_ids.contains(&orphan.id));
        assert_eq!(orphan.text, "Orphan text");
    }
    let destination = package.directory.join("Recovered.scbr");
    project.write(&destination).unwrap();
    assert_eq!(Project::read(&destination).unwrap(), project);
    assert_eq!(package.bytes(), before);
}

#[test]
fn binder_open_recovery_distinguishes_missing_damaged_and_unsupported() {
    let package = Package::new();
    let open_error = || {
        open_scrivener_with_warnings(&package.root)
            .err()
            .unwrap()
            .to_string()
    };
    assert!(open_error().contains("Missing project manifest"));
    package.corrupt_primary();
    assert!(open_error().contains("Invalid project XML"));
    package.archive(
        "binder.backup",
        &package.xml("Older", "2.0", package.project),
    );
    fs::write(
        package.manifest(),
        package.xml("Newer", "3.0", package.project),
    )
    .unwrap();
    let before = package.bytes();
    assert!(open_error().contains("unsupported"));
    assert_eq!(package.bytes(), before);
    // A complete newer version marker takes priority even with old-format XML.
    fs::write(
        package.manifest(),
        package.xml("Older", "2.0", package.project),
    )
    .unwrap();
    let marker = package.root.join("Files/version.txt");
    fs::write(&marker, "24").unwrap();
    assert!(open_error().contains("unsupported"));

    fs::remove_file(marker).unwrap();
    fs::write(
        package.manifest(),
        format!(
            "<ScrivenerProject Identifier='{}' Version='3.0' Creator='truncated",
            package.project
        ),
    )
    .unwrap();
    assert!(open_error().contains("unsupported"));
}

#[test]
fn binder_open_recovery_requires_supported_candidates_with_established_identity() {
    let package = Package::new();
    package.corrupt_primary();
    package.archive(
        "binder.autosave",
        &package.xml("Foreign", "2.0", Uuid::new_v4()),
    );
    package.archive(
        "binder.backup",
        &package.xml("New archive", "3.0", package.project),
    );
    let failure = open_scrivener_with_warnings(&package.root)
        .err()
        .unwrap()
        .to_string();
    assert!(failure.contains("different project"), "{failure}");
    assert!(failure.contains("unsupported"), "{failure}");
    package.archive(
        "binder.backup",
        &package.xml("Local", "2.0", package.project),
    );
    let recovered = open_scrivener_with_warnings(&package.root).unwrap();
    assert_eq!(recovered.project.get(package.first).unwrap().title, "Local");

    fs::remove_file(package.manifest()).unwrap();
    fs::remove_file(package.root.join("Files/binder.autosave")).unwrap();
    assert!(
        open_scrivener_with_warnings(&package.root)
            .err()
            .unwrap()
            .to_string()
            .contains("cannot be associated")
    );
    package.payload(package.first, "rtf", br"{\rtf1 Known payload}");
    let from_package = open_scrivener_with_warnings(&package.root).unwrap();
    let from_manifest = open_scrivener_with_warnings(&package.manifest()).unwrap();
    assert_eq!(from_package.project.id, package.project);
    assert_eq!(
        from_manifest
            .project
            .get(package.first)
            .unwrap()
            .text
            .trim(),
        "Known payload"
    );
}
