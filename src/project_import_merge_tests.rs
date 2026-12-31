use super::*;
use scribbler::{
    metadata::Choice,
    organization::{CollectionKind, ReferenceTarget},
    progress::{DocumentTarget, DocumentTargetUnit, Goal, Unit},
    project::{Item, Kind, Snapshot},
};

fn saved_workspace(
    directory: &PreparationDirectory,
    destination: &Project,
    source: &Project,
) -> (Workspace, PathBuf, PathBuf) {
    let destination_path = directory.0.join("Destination.scbr");
    let source_path = directory.0.join("Source.scbr");
    destination.write(&destination_path).unwrap();
    source.write(&source_path).unwrap();
    let mut workspace = Workspace::blank();
    workspace.load(destination.clone(), destination_path.clone());
    (workspace, destination_path, source_path)
}

fn field_dates(item: &mut Item, binder: u64, body: u64, synopsis: u64, notes: u64) {
    let mut value = serde_json::to_value(&*item).unwrap();
    value["modified_at"] = serde_json::json!(binder);
    value["merge_dates"] = serde_json::json!({
        "body": body,
        "synopsis": synopsis,
        "notes": notes,
    });
    *item = serde_json::from_value(value).unwrap();
}

fn staged_merge(destination: &Project, source: &Project) -> MergeOutcome {
    destination
        .stage_related_merge_review(source, &Default::default(), || false)
        .map_err(|error| error.to_string())
}

fn finish_from_worker(workspace: &mut Workspace, source: Project, enable_backup: bool) {
    workspace.start_related_import(source, RelatedChoice::Merge, enable_backup, &[]);
    let Some(ProjectImport::Progress(progress)) = workspace.project_import.take() else {
        panic!("merge failed to start: {:?}", workspace.problem);
    };
    let outcome = progress
        .finished
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    workspace.finish_related_merge(&egui::Context::default(), &progress.destination, outcome);
    assert!(workspace.problem.is_none(), "{:?}", workspace.problem);
}

#[test]
fn project_merge_a01_relatedness_choices_and_backup() {
    let directory = preparation_directory().unwrap();
    let destination = Project::new("Destination");
    let mut source = destination.clone();
    source.title = "Related".into();
    source.editor_attribution = Some("Morgan".into());
    source.items[0].children[0].text = "Merged body".into();
    source.items[0].children[0].mark_body_modified();
    let (mut workspace, destination_path, source_path) =
        saved_workspace(&directory, &destination, &source);
    let ctx = egui::Context::default();

    workspace.finish_project_import(Some(&destination_path));
    assert!(workspace.problem.take().unwrap().contains("already open"));
    let unrelated = directory.0.join("Unrelated.scbr");
    Project::new("Unrelated").write(&unrelated).unwrap();
    workspace.finish_project_import(Some(&unrelated));
    assert!(workspace.project_import.is_none());
    assert_eq!(workspace.project.items.last().unwrap().title, "Unrelated");

    workspace.finish_project_import(Some(&source_path));
    if let Some(ProjectImport::Choice { backup, .. }) = &mut workspace.project_import {
        *backup = true;
    } else {
        panic!("missing related project choice");
    }
    let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
        workspace.project_import_dialog(ui.ctx());
    });
    let output = ctx.run_ui(egui::RawInput::default(), |ui| {
        workspace.project_import_dialog(ui.ctx());
    });
    for label in [
        "Source editor: Morgan",
        "Cancel",
        "Import Only",
        "Import and Merge",
    ] {
        assert!(
            output.shapes.iter().any(|shape| matches!(
                &shape.shape, egui::Shape::Text(text) if text.galley.text() == label
            )),
            "missing {label}"
        );
    }
    let before_cancel = workspace.project.clone();
    workspace.cancel_project_import();
    assert_eq!(workspace.project, before_cancel);
    assert!(!workspace.preferences.backup_before_related_import);

    let config = BackupConfig {
        destination: directory.0.join("Backups"),
        on_open: false,
        on_close: false,
        compression: backup::Compression::None,
        retention: None,
        dated_names: true,
        retention_disabled: false,
    };
    fs::create_dir(&config.destination).unwrap();
    workspace.preferences.backup = Some(config.clone());
    for enabled in [false, true] {
        workspace.project = destination.clone();
        workspace.project.items[0].children[0].title = "Pending title".into();
        let pending = workspace.project.clone();
        let backup_count = backup::list_backups(&config, destination.id).unwrap().len();
        workspace.start_related_import(source.clone(), RelatedChoice::ImportOnly, enabled, &[]);
        assert!(workspace.problem.is_none(), "{:?}", workspace.problem);
        assert_eq!(workspace.project.items.last().unwrap().title, "Related");
        assert_eq!(workspace.project.items[0], pending.items[0]);
        let backups = backup::list_backups(&config, destination.id).unwrap();
        assert_eq!(backups.len(), backup_count + usize::from(enabled));
        assert_eq!(workspace.preferences.backup_before_related_import, enabled);
        if enabled {
            let recovered = directory.0.join("Recovered.scbr");
            backup::restore_validated(&backups[0], &recovered, |path| {
                Project::read(path)
                    .map(|_| ())
                    .map_err(std::io::Error::other)
            })
            .unwrap();
            assert_eq!(Project::read(recovered).unwrap(), pending);
        }

        workspace.project = destination.clone();
        destination.write(&destination_path).unwrap();
        finish_from_worker(&mut workspace, source.clone(), enabled);
        assert_eq!(workspace.project.items[0].children[0].text, "Merged body");
        assert_eq!(
            backup::list_backups(&config, destination.id).unwrap().len(),
            backup_count + 2 * usize::from(enabled)
        );
        workspace.saved = destination.clone();
    }

    let blocked = directory.0.join("Blocked Backups");
    fs::write(&blocked, "not a directory").unwrap();
    let missing = directory.0.join("Unavailable Backups");
    for destination in [blocked, missing.clone()] {
        workspace.preferences.backup = Some(BackupConfig {
            destination,
            ..config.clone()
        });
        for choice in [RelatedChoice::ImportOnly, RelatedChoice::Merge] {
            let before = workspace.project.clone();
            let saved_bytes = fs::read(&destination_path).unwrap();
            workspace.start_related_import(source.clone(), choice, true, &[]);
            assert!(
                workspace
                    .problem
                    .take()
                    .unwrap()
                    .contains("destination backup")
            );
            assert!(workspace.project_import.is_none());
            assert_eq!(workspace.project, before);
            assert_eq!(fs::read(&destination_path).unwrap(), saved_bytes);
        }
    }
    assert!(!missing.exists());
    assert_eq!(Project::read(source_path).unwrap(), source);
}

#[test]
fn project_merge_a02_binder_fields_body_conflicts_and_snapshots() {
    let directory = preparation_directory().unwrap();
    let mut destination = Project::new("Destination");
    destination.items[0].children.clear();
    let mut source = destination.clone();
    let cases = [
        (
            "new Binder",
            "old",
            "incoming",
            (10, 1),
            (20, 2),
            "incoming",
            Some("old"),
        ),
        (
            "old Binder",
            "old",
            "incoming",
            (20, 1),
            (10, 2),
            "incoming",
            Some("old"),
        ),
        (
            "older body",
            "local",
            "incoming",
            (10, 2),
            (20, 1),
            "local",
            Some("incoming"),
        ),
        (
            "equal body",
            "local",
            "incoming",
            (10, 2),
            (20, 2),
            "local",
            Some("incoming"),
        ),
        (
            "equal Binder",
            "local",
            "incoming",
            (10, 1),
            (10, 2),
            "local",
            None,
        ),
        ("empty source", "local", "", (10, 1), (20, 2), "local", None),
        (
            "empty destination",
            "",
            "incoming",
            (10, 2),
            (20, 1),
            "incoming",
            None,
        ),
        ("same body", "same", "same", (10, 1), (20, 2), "same", None),
    ];
    let source_label = Choice::new("Incoming");
    source.metadata.labels.push(source_label.clone());
    for (title, local, incoming, local_dates, incoming_dates, _, _) in cases {
        let mut item = Item::new(title, Kind::Text);
        let mut edited = item.clone();
        item.text = local.into();
        edited.text = incoming.into();
        edited.title.push_str(" edited");
        edited.included = false;
        edited.metadata.label = Some(source_label.id);
        edited
            .text_snapshots
            .push(Snapshot::new("Prior", "Source history".into()));
        field_dates(&mut item, local_dates.0, local_dates.1, 1, 1);
        field_dates(&mut edited, incoming_dates.0, incoming_dates.1, 1, 1);
        destination.items[0].children.push(item);
        source.items[0].children.push(edited);
    }
    let (mut workspace, path, _) = saved_workspace(&directory, &destination, &source);
    finish_from_worker(&mut workspace, source, false);
    let reopened = Project::read(path).unwrap();
    for (local_item, (_, local, incoming, local_dates, incoming_dates, expected, snapshot)) in
        destination.items[0].children.iter().zip(cases)
    {
        let item = reopened.get(local_item.id).unwrap();
        let binder_wins = incoming_dates.0 > local_dates.0;
        assert_eq!(item.title.ends_with(" edited"), binder_wins);
        assert_eq!(item.included, !binder_wins);
        assert_eq!(item.metadata.label.is_some(), binder_wins);
        assert_eq!(item.text, expected);
        if let Some(snapshot) = snapshot {
            assert!(
                item.text_snapshots
                    .iter()
                    .any(|entry| entry.text == snapshot)
            );
        }
        assert_eq!(
            item.text_snapshots
                .iter()
                .any(|entry| entry.title == "Prior"),
            local != incoming && incoming_dates.0 != local_dates.0
        );
        assert!(
            !item
                .text_snapshots
                .iter()
                .any(|entry| entry.text.is_empty())
        );
    }
}

#[test]
fn project_merge_a02_copies_document_targets_using_binder_dates() {
    let directory = preparation_directory().unwrap();
    let mut destination = Project::new("Destination");
    let [newer, older, unchanged, cleared, target_only] = [
        "Newer Binder",
        "Older Binder",
        "Unchanged Binder",
        "Cleared target",
        "Target-only edit",
    ]
    .map(|title| {
        let mut item = Item::new(title, Kind::Text);
        field_dates(&mut item, 10, 1, 1, 1);
        let id = item.id;
        destination.items[0].children.push(item);
        id
    });
    let original = DocumentTarget {
        goal: 500,
        ..Default::default()
    };
    let incoming = DocumentTarget {
        goal: 900,
        unit: DocumentTargetUnit::Characters,
        minimum: 800,
        allowance: 20,
        show_allowance: true,
        notify: true,
        ..Default::default()
    };
    let progress = destination.targets.get_or_insert_with(Default::default);
    let writing_goal = Goal {
        amount: 10_000,
        unit: Unit::Words,
    };
    progress.writing_goal = Some(writing_goal);
    for id in [newer, older, unchanged, cleared, target_only] {
        progress.set_document_target(id, original);
    }

    let mut fork = Workspace::blank();
    fork.project = destination.clone();
    // The normal target control must mark a target-only edit as a Binder change.
    fork.test_apply_document_target(target_only, incoming);
    let mut source = fork.project;
    let mut new_item = Item::new("Added", Kind::Text);
    field_dates(&mut new_item, 20, 1, 1, 1);
    let added = new_item.id;
    source.items[0].children.push(new_item);
    source.get_mut(newer).unwrap().title = "Renamed in fork".into();
    for (id, date) in [(newer, 20), (older, 5), (cleared, 20)] {
        field_dates(source.get_mut(id).unwrap(), date, 1, 1, 1);
    }
    let progress = source.targets.as_mut().unwrap();
    progress.writing_goal = None;
    for id in [newer, older, added] {
        progress.set_document_target(id, incoming);
    }
    progress.set_document_target(cleared, DocumentTarget::default());

    let (mut workspace, path, source_path) = saved_workspace(&directory, &destination, &source);
    let source_bytes = fs::read(&source_path).unwrap();
    finish_from_worker(&mut workspace, source, false);
    let reopened = Project::read(path).unwrap();
    assert_eq!(reopened.get(newer).unwrap().title, "Renamed in fork");
    let progress = reopened.targets.unwrap();
    assert_eq!(progress.writing_goal, Some(writing_goal));
    for id in [newer, added, target_only] {
        assert_eq!(progress.document_target(id), incoming);
    }
    for id in [older, unchanged] {
        assert_eq!(progress.document_target(id), original);
    }
    assert_eq!(progress.document_target(cleared), DocumentTarget::default());
    let collection = workspace.collection_location(false).unwrap().primary;
    let collections = reopened.organization_state.unwrap();
    let CollectionKind::Standard { items } = &collections.collection(collection).unwrap().kind
    else {
        panic!("expected standard collection");
    };
    assert_eq!(items, &[newer, cleared, target_only, added]);
    assert!(
        reopened
            .items
            .iter()
            .map(|item| item.id)
            .eq(destination.items.iter().map(|item| item.id))
    );
    assert_eq!(fs::read(source_path).unwrap(), source_bytes);
}

#[test]
fn project_merge_a03_notes_synopsis_bookmarks_and_affected_collection() {
    let directory = preparation_directory().unwrap();
    let mut destination = Project::new("Destination");
    destination.check_spelling_while_typing = true;
    destination.compile_settings = Some(Default::default());
    let item = &mut destination.items[0].children[0];
    let id = item.id;
    item.title = "Shared item".into();
    item.synopsis = Some("Destination synopsis".into());
    item.set_notes("Destination notes".into(), None);
    field_dates(item, 10, 10, 10, 20);
    let control = Item::new("Unchanged", Kind::Text);
    let unchanged = control.id;
    destination.items[0].children.push(control);
    let mut source = destination.clone();
    source.compile_settings = None;
    source.check_spelling_while_typing = false;
    let item = source.get_mut(id).unwrap();
    item.synopsis = Some("Source synopsis".into());
    item.set_notes("Source notes".into(), None);
    item.format_note(0..6, scribbler::rich_text::FormatChange::Italic(true));
    field_dates(item, 20, 10, 20, 10);
    let new = Item::new("New source item", Kind::Text);
    let new_id = new.id;
    source.items[0].children.push(new);
    source
        .organization_state
        .get_or_insert_with(Default::default)
        .add_bookmark(None, "New project bookmark", ReferenceTarget::Item(new_id))
        .unwrap();

    let (mut workspace, path, source_path) = saved_workspace(&directory, &destination, &source);
    let source_bytes = fs::read(&source_path).unwrap();
    workspace.commit_reference_title(id, "Local pending title".into());
    finish_from_worker(&mut workspace, source.clone(), false);
    assert!(workspace.binder_undo.is_empty());
    let collection = workspace.collection_location(false).unwrap().primary;
    workspace.open_in_pane(Some(id), false);
    workspace.open_in_pane(Some(collection), false);
    assert_eq!(
        workspace.collection_location(false).unwrap().primary,
        collection
    );
    let reopened = Project::read(path).unwrap();
    let organization = reopened.organization_state.as_ref().unwrap();
    let result = organization.collection(collection).unwrap();
    let CollectionKind::Standard { items } = &result.kind else {
        panic!("expected standard collection");
    };
    assert_eq!(result.name, "Merged Documents");
    assert_eq!(items[1..], [id, new_id]);
    assert!(!items.contains(&unchanged));
    let merge_folder = reopened
        .items
        .iter()
        .find(|item| item.title == "Project Merge")
        .expect("expected a top-level project merge folder");
    assert_eq!(merge_folder.kind, Kind::Folder);
    let [summary] = merge_folder.children.as_slice() else {
        panic!("expected the merge summary as the only child");
    };
    assert_eq!(summary.kind, Kind::Text);
    assert_eq!(summary.title, "Merge Summary");
    assert_eq!(summary.id, items[0]);
    assert!(
        reopened
            .get(destination.items[0].id)
            .unwrap()
            .children
            .iter()
            .any(|item| item.id == id)
    );
    assert!(!summary.rich_text.as_ref().unwrap().spans().is_empty());
    for text in [
        "Destination synopsis",
        "Source synopsis",
        "Destination notes",
        "Source notes",
    ] {
        assert!(summary.text.contains(text));
    }
    let item = reopened.get(id).unwrap();
    assert_eq!(item.synopsis.as_deref(), Some("Source synopsis"));
    assert_eq!(item.notes.as_deref(), Some("Destination notes"));
    assert!(
        organization
            .bookmarks_for(None)
            .any(|bookmark| bookmark.target == ReferenceTarget::Item(new_id))
    );
    assert!(reopened.check_spelling_while_typing);
    assert_eq!(reopened.compile_settings, destination.compile_settings);
    assert_eq!(fs::read(&source_path).unwrap(), source_bytes);
    assert_eq!(Project::read(source_path).unwrap(), source);
}

#[test]
fn project_merge_a04_placement_moves_trash_and_omissions() {
    let directory = preparation_directory().unwrap();
    let mut destination = Project::new("Destination");
    let left = Item::new("Left", Kind::Text);
    let right = Item::new("Right", Kind::Text);
    let trimmed = Item::new("Trimmed", Kind::Text);
    let moved = Item::new("Moved", Kind::Text);
    let trashed = Item::new("Explicit Trash", Kind::Text);
    let parent = Item::new("Shared parent", Kind::Folder);
    let [
        left_id,
        right_id,
        trimmed_id,
        moved_id,
        trashed_id,
        parent_id,
    ] = [&left, &right, &trimmed, &moved, &trashed, &parent].map(|item| item.id);
    destination.items[0].children = vec![
        right.clone(),
        left.clone(),
        trimmed,
        moved.clone(),
        trashed.clone(),
        parent.clone(),
    ];
    let mut source = destination.clone();
    let before = Item::new("Before", Kind::Text);
    let gap = Item::new("Gap", Kind::Text);
    let fallback = Item::new("Fallback", Kind::Text);
    let nested = Item::new("Nested", Kind::Text);
    let [before_id, gap_id, fallback_id, nested_id] =
        [&before, &gap, &fallback, &nested].map(|item| item.id);
    let mut parent = parent;
    parent.children = vec![nested];
    source.items[0].children = vec![before, left, gap, right, parent];
    source.items[0].title = "Changed designated root".into();
    source.items[1].id = Uuid::new_v4();
    source.items[1].children = vec![fallback];
    source.items[0]
        .children
        .last_mut()
        .unwrap()
        .children
        .push(Item::new("Nested second", Kind::Text));
    source.items[0]
        .children
        .last_mut()
        .unwrap()
        .children
        .last_mut()
        .unwrap()
        .children
        .push(moved);
    source.items[2].children = vec![trashed];

    let (mut workspace, path, _) = saved_workspace(&directory, &destination, &source);
    finish_from_worker(&mut workspace, source, false);
    let reopened = Project::read(path).unwrap();
    assert_eq!(reopened.items[0].title, destination.items[0].title);
    assert_eq!(reopened.items[1].id, destination.items[1].id);
    assert_eq!(
        reopened.items[0]
            .children
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        [
            right_id, before_id, left_id, gap_id, trimmed_id, moved_id, trashed_id, parent_id
        ]
    );
    assert_eq!(reopened.get(parent_id).unwrap().children[0].id, nested_id);
    assert_eq!(
        reopened
            .items
            .iter()
            .find(|item| item.kind == Kind::Folder)
            .unwrap()
            .children[0]
            .id,
        fallback_id
    );
    assert!(reopened.items[2].children.is_empty());
}

#[test]
fn project_merge_a05_interruption_and_publication_failure_are_recoverable() {
    let directory = preparation_directory().unwrap();
    let destination = Project::new("Destination");
    let mut source = destination.clone();
    for index in 0..50 {
        source.items[0]
            .children
            .push(Item::new(format!("Incoming {index}"), Kind::Text));
    }
    let (mut workspace, path, source_path) = saved_workspace(&directory, &destination, &source);
    let original_bytes = fs::read(&path).unwrap();
    let open_destination = workspace.project.clone();
    let source_bytes = fs::read(&source_path).unwrap();
    let mut calls = 0;
    let interrupted = destination
        .stage_related_merge(&source, || {
            calls += 1;
            calls > 10
        })
        .unwrap_err();
    assert!(
        matches!(interrupted, ProjectError::Io(error) if error.kind() == std::io::ErrorKind::Interrupted)
    );

    workspace.start_related_import(source.clone(), RelatedChoice::Merge, false, &[]);
    assert!(workspace.project_import.is_some());
    workspace.cancel_project_import();
    assert_eq!(workspace.status, "Project merge interrupted.");
    assert_eq!(fs::read(&path).unwrap(), original_bytes);
    assert_eq!(workspace.project, open_destination);

    workspace.project.items[0].children[0].text = "An edit during staging".into();
    let concurrent = workspace.project.clone();
    workspace.finish_related_merge(
        &egui::Context::default(),
        &open_destination,
        staged_merge(&open_destination, &source),
    );
    assert!(workspace.problem.take().unwrap().contains("changed while"));
    assert_eq!(workspace.project, concurrent);
    assert_eq!(fs::read(&path).unwrap(), original_bytes);
    workspace.project = open_destination.clone();

    let recovered = directory.0.join("Recoverable.scbr");
    fs::rename(&path, &recovered).unwrap();
    fs::create_dir(&path).unwrap();
    workspace.finish_related_merge(
        &egui::Context::default(),
        &open_destination,
        staged_merge(&open_destination, &source),
    );
    assert!(
        workspace
            .problem
            .take()
            .unwrap()
            .contains("Could not save the merged project")
    );
    assert_eq!(workspace.project, open_destination);
    assert_eq!(workspace.saved, destination);
    assert_eq!(fs::read(&recovered).unwrap(), original_bytes);
    assert_eq!(Project::read(&recovered).unwrap(), destination);

    fs::remove_dir(&path).unwrap();
    fs::rename(recovered, &path).unwrap();
    finish_from_worker(&mut workspace, source.clone(), false);
    let reopened = Project::read(path).unwrap();
    assert_eq!(reopened.items[0].children, source.items[0].children);
    assert_eq!(fs::read(&source_path).unwrap(), source_bytes);
    assert_eq!(Project::read(source_path).unwrap(), source);
}

#[test]
fn merge_progress_cancel_discards_a_finished_worker_result() {
    use egui::accesskit::{Action, ActionRequest, TreeId};

    let directory = preparation_directory().unwrap();
    let destination = Project::new("Destination");
    let mut source = destination.clone();
    source.items[0]
        .children
        .push(Item::new("Incoming", Kind::Text));
    let (mut workspace, path, source_path) = saved_workspace(&directory, &destination, &source);
    let original = fs::read(&path).unwrap();
    let source_bytes = fs::read(&source_path).unwrap();
    let open_destination = workspace.project.clone();
    let (sender, finished) = mpsc::channel();
    let canceled = Arc::new(AtomicBool::new(false));
    workspace.project_import = Some(ProjectImport::Progress(MergeProgress {
        destination: Arc::new(open_destination.clone()),
        canceled: Arc::clone(&canceled),
        finished,
        review_input: None,
    }));
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let output = ctx.run_ui(Default::default(), |ui| {
        workspace.project_import_dialog(ui.ctx());
    });
    let cancel = output
        .platform_output
        .accesskit_update
        .unwrap()
        .nodes
        .into_iter()
        .find(|(_, node)| node.label() == Some("Cancel"))
        .unwrap()
        .0;
    let outcome = staged_merge(&open_destination, &source);
    assert!(matches!(&outcome, Ok((_, Some(_), _))));
    sender.send(outcome).unwrap();

    let click = egui::Event::AccessKitActionRequest(ActionRequest {
        action: Action::Click,
        target_tree: TreeId::ROOT,
        target_node: cancel,
        data: None,
    });
    let _ = ctx.run_ui(
        egui::RawInput {
            events: vec![click],
            ..Default::default()
        },
        |ui| workspace.project_import_dialog(ui.ctx()),
    );
    let _ = ctx.run_ui(Default::default(), |ui| {
        workspace.project_import_dialog(ui.ctx());
    });
    assert!(canceled.load(Ordering::Relaxed));
    assert!(workspace.project_import.is_none());
    assert_eq!(workspace.status, "Project merge interrupted.");
    assert_eq!(workspace.project, open_destination);
    assert_eq!(fs::read(path).unwrap(), original);
    assert_eq!(fs::read(source_path).unwrap(), source_bytes);
}
