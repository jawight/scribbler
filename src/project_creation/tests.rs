use super::{management::export_template, *};
use std::fs;
use uuid::Uuid;

struct Destination(PathBuf);

impl Destination {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("scribbler-create-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn project(&self, name: &str) -> PathBuf {
        self.0.join(format!("{name}.{PROJECT_EXTENSION}"))
    }
}

impl Drop for Destination {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn project_creation_preserves_source_settings_and_content() {
    let destination = Destination::new();
    let source = destination.project("Template");
    let path = destination.project("New Project");
    let mut template = Project::new("Template");
    template.check_spelling_while_typing = true;
    template.items[0].children[0].text = "Starter content".into();
    template.write_new(&source).unwrap();
    let mut workspace = Workspace::blank();
    workspace.create_project(Template::File(source.clone()), path.clone());

    assert_eq!(workspace.project.title, "New Project");
    assert_ne!(workspace.project.id, template.id);
    assert!(workspace.project.check_spelling_while_typing);
    let id = workspace.selected.unwrap();
    assert_eq!(workspace.project.get(id).unwrap().text, "Starter content");
    workspace.project.get_mut(id).unwrap().text = "Edited copy".into();
    workspace.project.write(&path).unwrap();
    assert_eq!(Project::read(&source).unwrap(), template);
    fs::remove_file(source).unwrap();
    assert_eq!(
        Project::read(path).unwrap().get(id).unwrap().text,
        "Edited copy"
    );
}

#[test]
fn project_creation_handles_collisions_and_invalid_templates() {
    let destination = Destination::new();
    let path = destination.project("Existing Project");
    fs::write(&path, "Existing data").unwrap();
    let mut workspace = Workspace::blank();
    workspace.create_project(Template::Blank, path.clone());
    assert!(workspace.problem.is_some());
    assert!(workspace.path.is_none());
    assert_eq!(fs::read_to_string(&path).unwrap(), "Existing data");

    let new_path = destination.project("Invalid Template Copy");
    workspace.problem = None;
    workspace.create_project(Template::File(path), new_path.clone());
    assert!(workspace.problem.is_some());
    assert!(workspace.path.is_none());
    assert!(!new_path.exists());
    assert_eq!(fs::read_dir(&destination.0).unwrap().count(), 1);
}
fn workspace(root: &Destination) -> Workspace {
    let mut workspace = Workspace::blank();
    workspace.preferences_path = Some(root.0.join("preferences.json"));
    workspace
}

fn starter(title: &str, category: &str, text: &str) -> Starter {
    let mut project = Project::new("Source");
    project.items[0].children[0].text = text.into();
    Starter {
        id: Uuid::new_v4(),
        metadata: Metadata {
            title: title.into(),
            category: category.into(),
            ..Default::default()
        },
        project,
    }
}

fn install(workspace: &Workspace, filename: &str, starter: &Starter) -> PathBuf {
    let path = catalog::native_path(&workspace.template_directory().unwrap(), filename);
    catalog::publish(&path, starter, false).unwrap();
    path
}

#[test]
fn project_templates_a01_catalog_defaults_and_stale_selections() {
    let root = Destination::new();
    let mut workspace = workspace(&root);
    let a = install(
        &workspace,
        "Alpha",
        &starter("Shared title", "Workshop", "alpha"),
    );
    let b = install(
        &workspace,
        "Beta",
        &starter("Shared title", "Workshop", "beta"),
    );
    let unknown = install(
        &workspace,
        "Fallback title",
        &starter("", "Workshop", "fallback"),
    );
    fs::write(a.with_file_name("broken.scribbler-template"), b"malformed").unwrap();
    Project::new("Legacy title")
        .write_new(a.with_file_name("Legacy.scbr"))
        .unwrap();
    let entries = workspace.templates();
    for category in catalog::CATEGORIES {
        assert!(
            entries
                .iter()
                .any(|entry| catalog::eligible(entry, category))
        );
    }
    assert!(
        entries
            .iter()
            .any(|entry| entry.path.as_ref() == Some(&unknown) && entry.title == "Fallback title")
    );
    assert!(entries.iter().any(|entry| entry.title == "Legacy"));
    assert!(!entries.iter().any(|entry| entry.title == "broken"));
    assert!(entries.iter().any(
        |entry| entry.choice == Choice::Tutorial && entry.category == catalog::GETTING_STARTED
    ));
    let equal: Vec<_> = entries
        .iter()
        .filter(|entry| entry.title == "Shared title")
        .collect();
    assert_eq!(equal[0].path.as_ref(), Some(&a));
    assert_eq!(equal[1].path.as_ref(), Some(&b));

    let choice = equal[0].choice.clone();
    for (from_all, category) in [(true, "All"), (false, "Workshop")] {
        workspace.preferences.default_project_template = Some(DefaultChoice {
            choice: choice.clone(),
            from_all,
        });
        workspace.persist_preferences();
        workspace.preferences =
            crate::Preferences::read(workspace.preferences_path.as_ref().unwrap()).unwrap();
        workspace.open_template_chooser();
        assert_eq!(workspace.template_chooser.category, category);
        assert_eq!(workspace.template_chooser.choice.as_ref(), Some(&choice));
    }
    workspace.preferences.show_getting_started = false;
    workspace.refresh_template_chooser();
    assert_eq!(workspace.template_chooser.choice.as_ref(), Some(&choice));
    assert!(
        !workspace
            .template_chooser
            .entries
            .iter()
            .any(|entry| entry.choice == Choice::Tutorial)
    );

    fs::rename(&a, root.0.join("Moved template")).unwrap();
    workspace.open_template_chooser();
    assert_eq!(workspace.template_chooser.category, "All");
    assert_eq!(workspace.template_chooser.choice, Some(Choice::Blank));
    assert_eq!(
        workspace
            .templates()
            .iter()
            .filter(|entry| entry.title == "Shared title")
            .count(),
        1
    );
}

#[test]
fn project_templates_a02_save_create_and_copy_independence() {
    let root = Destination::new();
    let mut workspace = workspace(&root);
    let source = root.project("Source");
    let mut starter = starter(
        "Prompt",
        "Workshop",
        "<$projectname> by <$forename> <$surname>",
    );
    let body = &mut starter.project.items[0].children[0];
    let id = body.id;
    body.text_snapshots.push(body.snapshot("Writing history"));
    let mut rich = scribbler::rich_text::RichText::default();
    rich.apply(
        &body.text,
        0..14,
        scribbler::rich_text::FormatChange::Bold(true),
    );
    body.rich_text = Some(rich);
    let research = Item::new("Reference", Kind::Text);
    let research_id = research.id;
    starter.project.items[1].children.push(research);
    starter
        .project
        .playback_positions_ms
        .insert(research_id, 25);
    starter.project.editor_typewriter.panes[0] = true;
    starter.project.formatting.save_style(
        "Accent",
        scribbler::rich_text::StyleKind::Character,
        Default::default(),
    );
    starter.project.write_new(&source).unwrap();
    assert!(workspace.open_saved(starter.project.clone(), source.clone()));
    workspace.begin_save_template();
    let dialog = workspace.template_dialog.take().unwrap();
    workspace.apply_template_action(dialog, 1);
    let path = catalog::native_path(&workspace.template_directory().unwrap(), "Source");
    let installed = catalog::read(&path).unwrap();
    assert!(installed.project.get(id).unwrap().text_snapshots.is_empty());
    assert_eq!(installed.project.editor_typewriter, Default::default());
    assert!(installed.project.playback_positions_ms.is_empty());
    assert_eq!(Project::read(&source).unwrap(), starter.project);
    workspace.preferences.author.forename = "Ada".into();
    workspace.preferences.author.surname = "Lovelace".into();

    let create = |workspace: &Workspace, name: &str, skip_substitution| {
        let entries = workspace.templates();
        let entry = entries
            .iter()
            .find(|entry| entry.path.as_ref() == Some(&path))
            .unwrap();
        workspace
            .write_project_from_template(request_for(entry, skip_substitution), &root.project(name))
            .unwrap()
    };
    let mut a = create(&workspace, "First Draft", false);
    let b = create(&workspace, "Second Draft", true);
    assert_ne!(a.id, b.id);
    assert_eq!(a.get(id).unwrap().text, "First Draft by Ada Lovelace");
    assert!(
        a.get(id)
            .unwrap()
            .rich_text
            .as_ref()
            .unwrap()
            .format_at(0)
            .bold
    );
    assert_eq!(
        b.get(id).unwrap().text,
        "<$projectname> by <$forename> <$surname>"
    );
    assert_eq!(a.get(research_id).unwrap().title, "Reference");
    assert_eq!(a.formatting.styles.len(), 1);
    a.get_mut(id).unwrap().text = "Edited".into();
    a.write(root.project("First Draft")).unwrap();
    let c = create(&workspace, "Third Draft", false);
    assert_eq!(c.get(id).unwrap().text, "Third Draft by Ada Lovelace");
    let mut metadata = installed.metadata;
    metadata.starter_styles = false;
    catalog::edit(&path, metadata).unwrap();
    let d = create(&workspace, "Blank Styles", false);
    assert_eq!(
        d.formatting.styles,
        workspace.new_project("Blank".into()).formatting.styles
    );
    assert_eq!(
        catalog::read(&path)
            .unwrap()
            .project
            .formatting
            .styles
            .len(),
        1
    );
    assert!(!workspace.submit_project_creation(Template::Blank, None, &egui::Context::default()));
    assert_eq!(Project::read(&source).unwrap(), starter.project);
}

#[test]
fn project_templates_a03_save_collisions_import_export_and_failure_recovery() {
    let root = Destination::new();
    let mut workspace = workspace(&root);
    let first = starter("Working title", "Workshop", "first");
    let second = starter("Working title", "Workshop", "second");
    let initial = install(&workspace, "Working title", &first);
    let save = |workspace: &mut Workspace| {
        workspace.apply_template_action(
            Dialog::Save {
                project: Box::new(second.project.clone()),
                metadata: second.metadata.clone(),
            },
            1,
        );
        let dialog = workspace.template_dialog.take().unwrap();
        assert!(matches!(dialog, Dialog::Replace { .. }));
        dialog
    };
    // Cancel dismisses the collision dialog without dispatching a mutation.
    drop(save(&mut workspace));
    assert_eq!(catalog::read(&initial).unwrap().project, first.project);
    let keep = save(&mut workspace);
    workspace.apply_template_action(keep, 2);
    let duplicate = catalog::native_path(initial.parent().unwrap(), "Working title 2");
    assert_eq!(
        catalog::read(&duplicate).unwrap().metadata.title,
        "Working title 2"
    );
    assert_eq!(catalog::read(&initial).unwrap().project, first.project);

    let replace = save(&mut workspace);
    workspace.apply_template_action(replace, 1);
    assert_eq!(catalog::read(&initial).unwrap().project, second.project);

    let exported = catalog::native_path(&root.0, "Exported");
    export_template(&initial, &exported, "", false).unwrap();
    let another = catalog::native_path(&root.0, "Other");
    catalog::publish(&another, &first, false).unwrap();
    workspace.import_templates(vec![exported.clone(), another]);
    let installed = initial.with_file_name("Exported.scribbler-template");
    assert_eq!(catalog::read(&installed).unwrap().project, second.project);
    assert_eq!(
        workspace
            .templates()
            .iter()
            .filter(|entry| entry.path.is_some())
            .count(),
        4
    );
    catalog::publish(&exported, &first, true).unwrap();
    workspace.import_templates(vec![exported.clone()]);
    let skip = workspace.template_dialog.take().unwrap();
    workspace.apply_template_action(skip, 2);
    assert_eq!(catalog::read(&installed).unwrap().project, second.project);
    workspace.import_templates(vec![exported.clone()]);
    let overwrite = workspace.template_dialog.take().unwrap();
    workspace.apply_template_action(overwrite, 1);
    assert_eq!(catalog::read(&installed).unwrap().project, first.project);

    fs::write(&exported, "malformed").unwrap();
    workspace.import_templates(vec![exported.clone()]);
    assert!(
        workspace
            .problem
            .as_deref()
            .unwrap()
            .contains("Could not import")
    );
    assert_eq!(catalog::read(&installed).unwrap().project, first.project);
    assert!(export_template(&initial, &initial, "", false).is_err());
    let directory = root.0.join("Export destination.scribbler-template");
    fs::create_dir(&directory).unwrap();
    assert!(export_template(&initial, &directory, "", false).is_err());
    assert!(directory.is_dir());
    let mut invalid = Metadata {
        title: " blank ".into(),
        ..Default::default()
    };
    assert!(catalog::update_metadata(&mut invalid).is_err());
}

#[test]
fn project_templates_a04_edit_category_delete_and_partial_failure() {
    let root = Destination::new();
    let mut workspace = workspace(&root);
    let first = starter("First", "Workshop", "first");
    let second = starter("Second", "Workshop", "second");
    let first_path = install(&workspace, "First", &first);
    let second_path = install(&workspace, "Second", &second);
    workspace.open_template_chooser();
    let entries = workspace.templates();
    let choice = entries
        .iter()
        .find(|entry| entry.path.as_ref() == Some(&first_path))
        .unwrap()
        .choice
        .clone();
    let mut icon = io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2)
        .write_to(&mut icon, image::ImageFormat::Png)
        .unwrap();
    let mut metadata = Metadata {
        title: "First Revised".into(),
        category: "Temporary".into(),
        icon: Some(icon.into_inner()),
        starter_styles: false,
    };
    workspace.apply_template_action(
        Dialog::Edit {
            path: first_path.clone(),
            choice,
            metadata: metadata.clone(),
        },
        1,
    );
    let revised = first_path.with_file_name("First Revised.scribbler-template");
    assert!(!first_path.exists());
    let saved = catalog::read(&revised).unwrap();
    assert_eq!(saved.project, first.project);
    assert_eq!(saved.metadata.category, "Temporary");
    assert!(!saved.metadata.starter_styles);
    assert!(load_icon(saved.metadata.icon.as_deref().unwrap()).is_some());
    metadata.category = "Workshop".into();
    catalog::edit(&revised, metadata).unwrap();
    workspace.apply_template_action(
        Dialog::Rename {
            old: "Workshop".into(),
            new: "Renamed".into(),
            entries: Arc::new(workspace.templates()),
        },
        1,
    );
    assert_eq!(workspace.template_chooser.category, "Renamed");
    let entries = workspace.templates();
    for (path, name, expected) in [(&revised, "One", "first"), (&second_path, "Two", "second")] {
        let entry = entries
            .iter()
            .find(|entry| entry.path.as_ref() == Some(path))
            .unwrap();
        assert_eq!(entry.category, "Renamed");
        let project = workspace
            .write_project_from_template(request_for(entry, false), &root.project(name))
            .unwrap();
        assert_eq!(project.items[0].children[0].text, expected);
    }
    let delete = |path: &Path| {
        let entry = entries
            .iter()
            .find(|entry| entry.path.as_deref() == Some(path))
            .unwrap();
        Dialog::Delete {
            path: path.to_owned(),
            choice: entry.choice.clone(),
        }
    };
    drop(delete(&revised));
    assert!(revised.exists());
    assert!(
        entries
            .iter()
            .find(|entry| entry.choice == Choice::Essay)
            .unwrap()
            .path
            .is_none()
    );

    // Simulate a member becoming unavailable after the chooser was read.
    workspace.apply_template_action(delete(&second_path), 1);
    assert!(!second_path.exists());
    assert!(
        !workspace
            .templates()
            .iter()
            .any(|entry| entry.path.as_ref() == Some(&second_path))
    );
    let error = catalog::rename_category(&entries, "Renamed", "Partial").unwrap_err();
    assert!(error.to_string().contains("Second"));
    assert_eq!(
        catalog::read(&revised).unwrap().metadata.category,
        "Partial"
    );
}
