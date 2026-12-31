use super::*;
use std::path::PathBuf;

struct Fixture {
    path: PathBuf,
    directory: PathBuf,
    destination: PathBuf,
    workspace: Workspace,
    draft: Uuid,
    notes: Uuid,
}

impl Fixture {
    fn new() -> Self {
        let directory =
            std::env::temp_dir().join(format!("scribbler-sync-filter-{}", Uuid::new_v4()));
        let destination = directory.join("sync");
        for scope in ["Draft", "Notes"] {
            fs::create_dir_all(destination.join(scope)).unwrap();
        }
        let path = directory.join("Book.scbr");
        let mut project = Project::new("Book");
        project.items[0].children.clear();
        let draft = project.items[0].id;
        let notes = project.items[1].id;
        project.external_sync_config = Some(ExternalSync::new(SyncConfig {
            destination: destination.clone(),
            scope: SyncScope::All,
            format: SyncFormat::PlainText,
            ..Default::default()
        }));
        project.write(&path).unwrap();
        let mut workspace = Workspace::blank();
        assert!(workspace.open_saved(project, path.clone()));
        Self {
            path,
            directory,
            destination,
            workspace,
            draft,
            notes,
        }
    }

    fn config(&mut self) -> &mut SyncConfig {
        &mut self
            .workspace
            .project
            .external_sync_config
            .as_mut()
            .unwrap()
            .config
    }

    fn organization(&mut self) -> &mut scribbler::organization::Organization {
        self.workspace
            .project
            .organization_state
            .get_or_insert_default()
    }

    fn collection(&mut self, name: &str, items: Vec<Uuid>) -> Uuid {
        self.organization()
            .create_collection(name, CollectionKind::Standard { items })
    }

    fn select(&mut self, id: Uuid) {
        self.config().collection_filter = true;
        self.config().selected_collection = Some(id);
    }

    fn insert(&mut self, title: &str, text: &str, parent: Uuid, kind: Kind) -> Uuid {
        let mut item = Item::new(title, kind);
        let id = item.id;
        item.text = text.into();
        assert!(self.workspace.project.insert(item, parent, None));
        id
    }

    fn sync(&mut self) {
        let sync = self.workspace.project.external_sync_config.clone().unwrap();
        assert!(
            self.workspace.run_sync(sync, None, true),
            "{:?}",
            self.workspace.problem
        );
    }

    fn names(&self, scope: &str) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.destination.join(scope))
            .into_iter()
            .flatten()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn copy(&self, scope: &str, title: &str) -> PathBuf {
        let names = self.names(scope);
        let name = names.iter().find(|name| name.contains(title)).unwrap();
        self.destination.join(scope).join(name)
    }

    fn results(&self) -> Vec<Uuid> {
        self.workspace
            .external_sync
            .result
            .map_or_else(Vec::new, |id| self.workspace.collection_members(id))
    }

    fn reopen(&mut self) {
        let project = Project::read(&self.path).unwrap();
        let mut workspace = Workspace::blank();
        assert!(workspace.open_saved(project, self.path.clone()));
        self.workspace = workspace;
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

#[test]
fn escf_t01_setup_lists_eligible_collections_in_project_order() {
    let mut f = Fixture::new();
    let first = f.collection("First", vec![]);
    let generated = f.collection(UPDATED_DOCUMENTS, vec![]);
    let search = f
        .organization()
        .create_collection("Saved", CollectionKind::search("match"));
    let last = f.collection("Last", vec![]);
    let ids = |project: &Project| {
        SyncConfig::eligible_collections(project)
            .map(|collection| collection.id)
            .collect::<Vec<_>>()
    };
    assert!(!f.config().collection_filter);
    assert_eq!(ids(&f.workspace.project), vec![first, search, last]);
    let mut config = f.config().clone();
    let project = &f.workspace.project;
    let menu_state = |project: &Project, config: &mut SyncConfig| {
        let mut state = None;
        let _ = egui::Context::default().run_ui(Default::default(), |ui| {
            let (checkbox, picker) = collection_filter_menu(ui, project, config);
            state = Some((checkbox.enabled(), picker.enabled()));
        });
        state.unwrap()
    };
    assert_eq!(menu_state(project, &mut config), (true, false));
    config.collection_filter = true;
    assert_eq!(menu_state(project, &mut config), (true, true));
    config.scope = SyncScope::Writing;
    assert_eq!(menu_state(project, &mut config), (true, true));
    config.draft_enabled = false;
    assert_eq!(menu_state(project, &mut config), (false, false));
    config.scope = SyncScope::All;
    assert_eq!(menu_state(project, &mut config), (true, true));
    assert_eq!(
        menu_state(&Project::new("No collections"), &mut config),
        (false, false)
    );
    f.organization()
        .rename_collection(generated, "Review later")
        .unwrap();
    assert_eq!(
        ids(&f.workspace.project),
        vec![first, generated, search, last]
    );
}

#[test]
fn escf_t02_filter_intersects_ordinary_eligibility_in_each_scope() {
    for (draft, other) in [(true, false), (false, true), (true, true)] {
        let mut f = Fixture::new();
        let in_draft = f.insert("Draft member", "Text", f.draft, Kind::Text);
        let out_draft = f.insert("Draft outsider", "Text", f.draft, Kind::Text);
        let in_notes = f.insert("Notes member", "Text", f.notes, Kind::Text);
        let out_notes = f.insert("Notes outsider", "Text", f.notes, Kind::Text);
        let folder = f.insert("Folder member", "", f.notes, Kind::Folder);
        let collection = f.collection("Selected", vec![in_draft, in_notes, folder]);
        f.config().draft_enabled = draft;
        f.config().scope = if other {
            SyncScope::All
        } else {
            SyncScope::Writing
        };
        f.select(collection);
        f.sync();
        assert_eq!(f.names("Draft").len(), usize::from(draft));
        assert_eq!(f.names("Notes").len(), usize::from(other));
        if draft {
            f.copy("Draft", "Draft member");
        }
        if other {
            f.copy("Notes", "Notes member");
        }
        f.config().collection_filter = false;
        f.sync();
        assert_eq!(f.names("Draft").len(), usize::from(draft) * 2);
        assert_eq!(f.names("Notes").len(), usize::from(other) * 2);
        f.select(collection);
        let added = if draft { out_draft } else { out_notes };
        f.organization()
            .add_collection_item(collection, added)
            .unwrap();
        f.sync();
        assert_eq!(f.names("Draft").len(), usize::from(draft) * 2);
        assert_eq!(
            f.names("Notes").len(),
            usize::from(other) * if draft { 1 } else { 2 }
        );
    }
}

#[test]
fn escf_t03_empty_collection_imports_and_remembers_files_in_both_scopes() {
    let mut f = Fixture::new();
    f.insert("Draft outsider", "Text", f.draft, Kind::Text);
    f.insert("Notes outsider", "Text", f.notes, Kind::Text);
    let folder = f.insert("Import destination", "", f.notes, Kind::Folder);
    f.config().other_destination = Some(folder);
    let id = f.collection("Empty", vec![]);
    f.select(id);
    f.sync();
    assert!(f.names("Draft").is_empty());
    assert!(f.names("Notes").is_empty());
    fs::write(f.destination.join("Draft/New draft.txt"), "Imported draft").unwrap();
    fs::write(f.destination.join("Notes/New note.txt"), "Imported note").unwrap();
    fs::create_dir(f.destination.join("Notes/nested")).unwrap();
    fs::write(f.destination.join("Notes/nested/Ignored.txt"), "Ignored").unwrap();
    f.sync();
    let results = f.results();
    assert_eq!(results.len(), 2);
    assert_eq!(f.workspace.collection_members(id), results);
    assert_eq!(
        f.workspace.project.get(f.draft).unwrap().children[1].id,
        results[0]
    );
    assert_eq!(
        f.workspace.project.get(folder).unwrap().children[0].id,
        results[1]
    );
    let copies = [f.copy("Draft", "New draft"), f.copy("Notes", "New note")];
    f.reopen();
    f.sync();
    assert!(f.results().is_empty());
    assert_eq!(f.workspace.collection_members(id), results);
    assert!(copies.iter().all(|path| path.is_file()));
}

#[test]
fn escf_t04_saved_search_membership_follows_the_query() {
    let mut f = Fixture::new();
    let matched = f.insert("Original", "Needle", f.draft, Kind::Text);
    let later = f.insert("Later", "No match", f.draft, Kind::Text);
    let id = f
        .organization()
        .create_collection("Saved", CollectionKind::search("Needle"));
    f.select(id);
    fs::write(f.destination.join("Draft/Fits.txt"), "Needle imported").unwrap();
    fs::write(f.destination.join("Draft/Other.txt"), "Unrelated imported").unwrap();
    f.sync();
    let results = f.results();
    assert_eq!(results.len(), 2);
    let matching_import = results
        .iter()
        .copied()
        .find(|&id| f.workspace.project.get(id).unwrap().title == "Fits")
        .unwrap();
    let members = f.workspace.collection_members(id);
    assert_eq!(members.len(), 2);
    assert!(members.contains(&matched) && members.contains(&matching_import));
    assert!(f.workspace.problem.is_none());
    f.workspace.project.get_mut(later).unwrap().text = "Now contains Needle".into();
    f.sync();
    assert!(f.workspace.collection_members(id).contains(&later));
    assert!(f.copy("Draft", "Later").is_file());
}

#[test]
fn escf_t05_retirement_preserves_external_edits_and_reuses_associations() {
    let mut f = Fixture::new();
    let unchanged = f.insert("Unchanged", "Original one", f.draft, Kind::Text);
    let changed = f.insert("Changed", "Original two", f.draft, Kind::Text);
    let touched = f.insert("Touched", "Original three", f.draft, Kind::Text);
    let id = f.collection("Selected", vec![unchanged, changed, touched]);
    f.select(id);
    f.sync();
    let clean = f.copy("Draft", "Unchanged");
    let edited = f.copy("Draft", "Changed");
    let touched_copy = f.copy("Draft", "Touched");
    let modified = fs::metadata(&edited).unwrap().modified().unwrap();
    fs::write(&edited, "External version").unwrap();
    fs::File::options()
        .write(true)
        .open(&edited)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let modified = fs::metadata(&touched_copy).unwrap().modified().unwrap();
    fs::File::options()
        .write(true)
        .open(&touched_copy)
        .unwrap()
        .set_modified(modified + std::time::Duration::from_secs(15))
        .unwrap();
    f.organization()
        .replace_standard_collection_items(id, vec![])
        .unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let source = clean.parent().unwrap();
        let original_permissions = fs::metadata(source).unwrap().permissions();
        let held = f.directory.join("Held edit");
        let held_touched = f.directory.join("Held touch");
        fs::rename(&edited, &held).unwrap();
        fs::rename(&touched_copy, &held_touched).unwrap();
        fs::set_permissions(source, fs::Permissions::from_mode(0o555)).unwrap();
        let sync = f.workspace.project.external_sync_config.clone().unwrap();
        let removed = f.workspace.run_sync(sync, None, true);
        fs::set_permissions(source, original_permissions).unwrap();
        assert!(!removed);
        assert!(clean.is_file());
        fs::rename(held, &edited).unwrap();
        fs::rename(held_touched, &touched_copy).unwrap();
    }

    let archive = f.destination.join("Trashed Files");
    fs::write(&archive, "Obstruction").unwrap();
    let sync = f.workspace.project.external_sync_config.clone().unwrap();
    assert!(!f.workspace.run_sync(sync, None, true));
    assert_eq!(fs::read_to_string(&edited).unwrap(), "External version");
    fs::remove_file(&archive).unwrap();
    fs::create_dir(&archive).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let original_permissions = fs::metadata(&archive).unwrap().permissions();
        fs::set_permissions(&archive, fs::Permissions::from_mode(0o555)).unwrap();
        let sync = f.workspace.project.external_sync_config.clone().unwrap();
        let archived = f.workspace.run_sync(sync, None, true);
        fs::set_permissions(&archive, original_permissions).unwrap();
        assert!(!archived);
        assert_eq!(fs::read_to_string(&edited).unwrap(), "External version");
    }
    let archived = archive.join(edited.file_name().unwrap());
    fs::write(&archived, "Earlier archive").unwrap();

    f.sync();
    assert!(f.names("Draft").is_empty());
    assert!(!archive.join(clean.file_name().unwrap()).exists());
    assert_eq!(fs::read_to_string(archived).unwrap(), "Earlier archive");
    let collision_copy = archive.join(format!(
        "{}-1.txt",
        edited.file_stem().unwrap().to_str().unwrap()
    ));
    assert_eq!(
        fs::read_to_string(collision_copy).unwrap(),
        "External version"
    );
    assert_eq!(
        fs::read_to_string(archive.join(touched_copy.file_name().unwrap())).unwrap(),
        "Original three"
    );
    f.organization()
        .replace_standard_collection_items(id, vec![unchanged, changed, touched])
        .unwrap();
    f.sync();
    for (path, item, text) in [
        (&clean, unchanged, "Original one"),
        (&edited, changed, "Original two"),
        (&touched_copy, touched, "Original three"),
    ] {
        assert_eq!(fs::read_to_string(path).unwrap(), text);
        assert_eq!(f.workspace.project.get(item).unwrap().text, text);
    }
}

#[test]
fn escf_t06_missing_selection_uses_ordinary_eligibility_after_reopen() {
    for additional in [false, true] {
        let mut f = Fixture::new();
        let item = f.insert("Outsider", "Body", f.draft, Kind::Text);
        let id = f.collection("Selected", vec![]);
        if additional {
            f.collection("Other eligible", vec![]);
        }
        f.select(id);
        f.sync();
        f.organization().rename_collection(id, "Renamed").unwrap();
        f.workspace.project.write(&f.path).unwrap();
        f.reopen();
        assert_eq!(f.config().selected_collection, Some(id));
        assert_eq!(
            f.config()
                .clone()
                .active_collection(&f.workspace.project)
                .unwrap()
                .name,
            "Renamed"
        );
        assert!(f.organization().remove_collection(id));
        f.workspace.project.write(&f.path).unwrap();
        f.reopen();
        assert_eq!(f.config().selected_collection, Some(id));
        assert!(
            f.config()
                .clone()
                .active_collection(&f.workspace.project)
                .is_none()
        );
        f.sync();
        assert!(f.copy("Draft", "Outsider").is_file());
        assert!(f.workspace.project.get(item).is_some());
        assert!(f.workspace.problem.is_none());
        assert_eq!(f.config().selected_collection, Some(id));
    }
}
