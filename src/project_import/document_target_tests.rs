use super::*;
use scribbler::progress::{DocumentTarget, DocumentTargetUnit, Goal, Unit};

const POSITIVE: &str = r#"<Target Type="Words" Notify="Yes" Min="400" Buffer="50" ShowBuffer="Yes" ShowOverrun="Yes">600</Target>"#;
const ZERO: &str =
    r#"<Target Type="Characters" Notify="Yes" Min="120" Buffer="25" ShowBuffer="Yes">0</Target>"#;
const RTF: &[u8] = br"{\rtf1\ansi One two}";

fn expected_targets() -> [DocumentTarget; 3] {
    [
        DocumentTarget {
            goal: 600,
            minimum: 400,
            allowance: 50,
            show_allowance: true,
            show_overrun: true,
            notify: true,
            unit: DocumentTargetUnit::Words,
        },
        DocumentTarget {
            unit: DocumentTargetUnit::Characters,
            minimum: 120,
            allowance: 25,
            show_allowance: true,
            notify: true,
            ..DocumentTarget::default()
        },
        DocumentTarget::default(),
    ]
}

struct Source {
    directory: PreparationDirectory,
    package: PathBuf,
    manifest: PathBuf,
    xml: String,
    ids: Vec<Uuid>,
}

impl Source {
    fn new(targets: &[(&str, &str)]) -> Self {
        let directory = preparation_directory().unwrap();
        let package = directory.0.join("Source.scriv");
        let manifest = package.join("Source.scrivx");
        let ids: Vec<_> = targets.iter().map(|_| Uuid::new_v4()).collect();
        let [draft, research, trash] = std::array::from_fn::<_, 3, _>(|_| Uuid::new_v4());
        let mut documents = String::new();
        for ((kind, target), id) in targets.iter().zip(&ids) {
            documents.push_str(&format!(
                r#"<BinderItem UUID="{id}" Type="{kind}"><Title>Matching title</Title><TextSettings>{target}</TextSettings></BinderItem>"#
            ));
        }
        let xml = format!(
            r#"<ScrivenerProject Version="2.0"><Binder>
            <BinderItem UUID="{draft}" Type="DraftFolder"><Children>{documents}</Children></BinderItem>
            <BinderItem UUID="{research}" Type="ResearchFolder"/>
            <BinderItem UUID="{trash}" Type="TrashFolder"/>
            </Binder></ScrivenerProject>"#
        );
        fs::create_dir_all(package.join("Files/Data")).unwrap();
        fs::write(&manifest, &xml).unwrap();
        let source = Self {
            directory,
            package,
            manifest,
            xml,
            ids,
        };
        let content = source.content();
        fs::create_dir_all(content.parent().unwrap()).unwrap();
        fs::write(content, RTF).unwrap();
        source
    }

    fn content(&self) -> PathBuf {
        self.package
            .join("Files/Data")
            .join(self.ids[0].to_string())
            .join("content.rtf")
    }

    fn assert_unchanged(&self) {
        assert_eq!(fs::read(&self.manifest).unwrap(), self.xml.as_bytes());
        assert_eq!(fs::read(self.content()).unwrap(), RTF);
    }

    fn reopen(&self, project: &Project) -> Project {
        let path = self.directory.0.join("Native.scbr");
        project.write(&path).unwrap();
        Project::read(path).unwrap()
    }
}

fn target(project: &Project, id: Uuid) -> DocumentTarget {
    project.targets.as_ref().unwrap().document_target(id)
}

#[test]
fn dti_t01_convert_save_reopen() {
    let source = Source::new(&[("Text", POSITIVE), ("Text", ZERO), ("Text", "")]);
    let mut workspace = Workspace::blank();
    workspace.convert_external_project(&source.package);
    assert!(workspace.problem.is_none());
    assert!(workspace.path.is_none());
    for (&id, expected) in source.ids.iter().zip(expected_targets()) {
        assert_eq!(workspace.test_document_target_sheet(id), expected);
    }
    workspace.test_apply_document_target(source.ids[0], expected_targets()[0]);
    assert_eq!(
        workspace.test_document_target_sheet(source.ids[1]).unit,
        DocumentTargetUnit::Words,
    );
    let reopened = source.reopen(&workspace.project);
    for (&id, expected) in source.ids.iter().zip(expected_targets()) {
        let actual = target(&reopened, id);
        assert_eq!(actual, expected);
        assert_eq!(actual.progress(2).is_some(), expected.goal > 0);
    }
    assert_eq!(reopened.targets.as_ref().unwrap().item_goals.len(), 1);
    source.assert_unchanged();
}

#[test]
fn dti_t02_copy_twice_and_isolate_destination() {
    let source = Source::new(&[("Text", POSITIVE), ("Text", ZERO), ("Text", "")]);
    let mut workspace = Workspace::blank();
    let control = &mut workspace.project.items[0].children[0];
    control.title = "Matching title".into();
    let id = control.id;
    let destination = workspace
        .project
        .targets
        .get_or_insert_with(Default::default);
    destination.writing_goal = Some(Goal {
        amount: 2000,
        unit: Unit::Characters,
    });
    destination.session_goal = Some(Goal {
        amount: 200,
        unit: Unit::Words,
    });
    destination
        .history
        .push(destination.current_session.clone());
    let control_target = DocumentTarget {
        goal: 9,
        ..DocumentTarget::default()
    };
    destination.set_document_target(id, control_target);
    let baseline = destination.clone();
    workspace.test_apply_document_target(id, control_target);

    for _ in 0..2 {
        workspace.finish_project_import(Some(&source.package));
        assert!(workspace.problem.is_none());
    }
    let second_group = workspace.project.items.last().unwrap();
    let second_zero = second_group.children[0].children[1].id;
    assert_eq!(
        workspace.test_document_target_sheet(second_zero).unit,
        DocumentTargetUnit::Words,
    );
    let mut reopened = source.reopen(&workspace.project);
    let copies: Vec<Vec<Uuid>> = reopened
        .items
        .iter()
        .rev()
        .take(2)
        .map(|group| {
            group.children[0]
                .children
                .iter()
                .map(|item| item.id)
                .collect()
        })
        .collect();
    for (second_and_first, (&original, expected)) in copies[0]
        .iter()
        .zip(&copies[1])
        .zip(source.ids.iter().zip(expected_targets()))
    {
        let (&second, &first) = second_and_first;
        assert_ne!(second, first);
        assert_ne!(second, original);
        assert_ne!(first, original);
        assert_eq!(target(&reopened, first), expected);
        assert_eq!(target(&reopened, second), expected);
    }
    let progress = reopened.targets.as_mut().unwrap();
    progress.set_document_target(
        copies[0][0],
        DocumentTarget {
            allowance: 19,
            ..expected_targets()[0]
        },
    );
    assert_eq!(progress.document_target(copies[0][0]).allowance, 19);
    assert_eq!(
        progress.document_target(copies[1][0]),
        expected_targets()[0]
    );
    assert_eq!(progress.document_target(id), control_target);
    assert_eq!(progress.writing_goal, baseline.writing_goal);
    assert_eq!(progress.session_goal, baseline.session_goal);
    assert_eq!(progress.history, baseline.history);
    source.assert_unchanged();
}

#[test]
fn dti_t03_defaults_and_field_warnings_in_both_paths() {
    let targets = [
        ("Text", r#"<Target Type="Other" AllowOver="yEs"/>"#),
        (
            "Text",
            r#"<Target ShowOverrun="No" AllowOver="Yes">15</Target>"#,
        ),
        (
            "Text",
            r#"<Target ShowOverrun="maybe" AllowOver="Yes" Min="70">3</Target>"#,
        ),
        (
            "Text",
            r#"<Target Min="oops" Buffer="12" Notify="Yes">5</Target>"#,
        ),
        ("Text", r#"<Target Min="40" Buffer="-5">6</Target>"#),
        ("Text", r#"<Target Min="15">2.5</Target>"#),
        (
            "Text",
            r#"<Target Min="18446744073709551616" Notify="maybe">7</Target>"#,
        ),
        ("Text", r#"<Target ShowBuffer="?">8</Target>"#),
        ("Text", POSITIVE),
        ("PDF", r#"<Target Notify="?">broken</Target>"#),
    ];
    let source = Source::new(&targets);
    let make_target = |goal, minimum, allowance| DocumentTarget {
        goal,
        minimum,
        allowance,
        ..DocumentTarget::default()
    };
    let expected = [
        DocumentTarget {
            show_overrun: true,
            ..DocumentTarget::default()
        },
        make_target(15, 0, 0),
        make_target(3, 70, 0),
        DocumentTarget {
            notify: true,
            ..make_target(5, 0, 12)
        },
        make_target(6, 40, 0),
        make_target(0, 15, 0),
        make_target(7, 0, 0),
        make_target(8, 0, 0),
        expected_targets()[0],
        DocumentTarget::default(),
    ];
    for convert in [true, false] {
        let mut workspace = Workspace::blank();
        if convert {
            workspace.convert_external_project(&source.package);
        } else {
            workspace.finish_project_import(Some(&source.package));
        }
        let warnings = workspace.problem.as_deref().unwrap();
        let warned: Vec<_> = warnings.lines().skip(1).collect();
        assert_eq!(warned.len(), 6, "{warnings}");
        for (index, fields) in [
            "ShowOverrun",
            "Min",
            "Buffer",
            "Goal",
            "Min, Notify",
            "ShowBuffer",
        ]
        .into_iter()
        .enumerate()
        {
            assert!(
                warned[index].contains(&source.ids[index + 2].to_string()),
                "{warnings}"
            );
            assert!(
                warned[index].ends_with(&format!(": {fields}.")),
                "{warnings}"
            );
        }
        let reopened = source.reopen(&workspace.project);
        let items = if convert {
            &reopened.items[0].children
        } else {
            &reopened.items.last().unwrap().children[0].children
        };
        assert_eq!(items.len(), expected.len());
        for (item, expected) in items.iter().zip(expected) {
            assert_eq!(target(&reopened, item.id), expected);
        }
        source.assert_unchanged();
    }
}

#[test]
fn dti_t04_cancel_and_decline_recovery() {
    let valid = Source::new(&[("Text", POSITIVE)]);
    let mut invalid = Source::new(&[("Text", POSITIVE)]);
    invalid.xml = "<ScrivenerProject Version=\"2.0\"><Binder>".into();
    fs::write(&invalid.manifest, &invalid.xml).unwrap();

    let mut workspace = Workspace::blank();
    let id = workspace.project.items[0].children[0].id;
    let progress = workspace
        .project
        .targets
        .get_or_insert_with(Default::default);
    progress.set_document_target(id, expected_targets()[0]);
    progress.history.push(progress.current_session.clone());
    let saved = valid.directory.0.join("Destination.scbr");
    workspace.project.write(&saved).unwrap();
    let bytes = fs::read(&saved).unwrap();
    workspace.path = Some(saved.clone());
    let before = workspace.project.clone();

    workspace.finish_project_import(None);
    assert_eq!(workspace.project, before);
    assert!(workspace.project_import.is_none());
    workspace.finish_project_import(Some(&invalid.package));
    assert!(matches!(
        workspace.project_import,
        Some(ProjectImport::FlatRecovery(_))
    ));
    workspace.cancel_project_import();
    assert!(workspace.project_import.is_none());
    assert_eq!(workspace.project, before);
    assert!(!workspace.dirty());
    workspace.convert_external_project(&invalid.package);
    assert!(
        workspace
            .problem
            .as_deref()
            .unwrap()
            .contains("Invalid project XML")
    );
    assert_eq!(workspace.project, before);
    assert_eq!(fs::read(saved).unwrap(), bytes);
    valid.assert_unchanged();
    invalid.assert_unchanged();
}
