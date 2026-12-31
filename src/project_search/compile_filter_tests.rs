use super::*;

const QUERY: &str = "Probe match";
const OPTIONS: SearchOptions = SearchOptions {
    additional_fields: Vec::new(),
    custom_toggle_from_all: false,
    field: SearchField::Title,
    mode: SearchMatch::WholeWords,
    scope: SearchScope::Project,
    order: SearchOrder::Binder,
    case_sensitive: false,
    ignore_diacritics: false,
    exclude_trash: false,
    exclude_templates: false,
    compile_mode: SearchCompileMode::Both,
    selected_only: false,
    find_duplicates: false,
    invert_results: false,
};

fn item(title: &str, kind: Kind, included: bool) -> Item {
    let mut row = Item::new(title, kind);
    row.included = included;
    row
}

fn fixture() -> Project {
    let mut project = Project::new("Compile filters");
    let mut folder = item("F", Kind::Folder, false);
    folder.children = vec![
        item("Probe match A", Kind::Text, true),
        item("Probe match B", Kind::Text, false),
        item("C", Kind::Text, true),
    ];
    project.items[0].children = vec![folder, item("G", Kind::Folder, true)];
    project.items[1].children = vec![
        item("Probe match R", Kind::Text, true),
        item("Probe match S", Kind::Text, false),
    ];
    project.items[2].children = vec![
        item("Probe match T", Kind::Text, true),
        item("Probe match U", Kind::Text, false),
    ];
    project
}

fn titles<'a>(
    project: &'a Project,
    query: &str,
    options: SearchOptions,
    selection: &[Uuid],
) -> Vec<&'a str> {
    search_with_selection(project, query, options.clone(), selection)
        .into_iter()
        .map(|row| row.title.as_str())
        .collect()
}

#[test]
fn pscf_t01_compile_check_transitions() {
    let project = fixture();
    let mut options = OPTIONS;
    for (mode, expected, click) in [
        (
            SearchCompileMode::Both,
            &[
                "Probe match A",
                "Probe match B",
                "Probe match R",
                "Probe match S",
                "Probe match T",
                "Probe match U",
            ][..],
            Some(SearchCompileMode::toggle_excluded as fn(&mut SearchCompileMode)),
        ),
        (
            SearchCompileMode::Included,
            &["Probe match A", "Probe match R", "Probe match T"][..],
            Some(SearchCompileMode::toggle_included),
        ),
        (
            SearchCompileMode::Excluded,
            &["Probe match B", "Probe match S", "Probe match U"][..],
            Some(SearchCompileMode::toggle_included),
        ),
        (
            SearchCompileMode::Both,
            &[
                "Probe match A",
                "Probe match B",
                "Probe match R",
                "Probe match S",
                "Probe match T",
                "Probe match U",
            ][..],
            None,
        ),
    ] {
        assert_eq!(options.compile_mode, mode);
        assert_eq!(titles(&project, QUERY, options.clone(), &[]), expected);
        if let Some(click) = click {
            click(&mut options.compile_mode);
        }
    }
    options.compile_mode.toggle_included();
    options.compile_mode.toggle_excluded();
    assert_eq!(options.compile_mode, SearchCompileMode::Included);
}

#[test]
fn pscf_t02_draft_rename_and_binder_selection() {
    let mut project = fixture();
    project.items[0].title = "Manuscript".to_owned();
    let folder = project.items[0].children[0].id;
    let research = project.items[1].children[0].id;
    for (compile_mode, draft, combined) in [
        (
            SearchCompileMode::Both,
            &["Probe match A", "Probe match B"][..],
            &["Probe match A", "Probe match B", "Probe match R"][..],
        ),
        (
            SearchCompileMode::Included,
            &["Probe match A"][..],
            &["Probe match A", "Probe match R"][..],
        ),
        (
            SearchCompileMode::Excluded,
            &["Probe match B"][..],
            &["Probe match B"][..],
        ),
    ] {
        let options = SearchOptions {
            scope: SearchScope::Draft,
            compile_mode,
            ..OPTIONS
        };
        assert_eq!(titles(&project, QUERY, options.clone(), &[]), draft);
        let selection_options = SearchOptions {
            selected_only: true,
            ..options.clone()
        };
        assert_eq!(titles(&project, QUERY, selection_options.clone(), &[folder]), draft);
        assert_eq!(
            titles(&project, QUERY, selection_options.clone(), &[folder, research]),
            combined
        );
    }
}

#[test]
fn pscf_t03_folders_and_root_eligibility() {
    let mut project = fixture();
    project.items[0].children[0].title = "Probe match F".into();
    project.items[0].children[1].title = "Probe match G".into();
    project.items[1].included = true;
    for (compile_mode, expected) in [
        (
            SearchCompileMode::Included,
            ["Probe match A", "Probe match G"],
        ),
        (
            SearchCompileMode::Excluded,
            ["Probe match F", "Probe match B"],
        ),
    ] {
        let options = SearchOptions {
            scope: SearchScope::Draft,
            compile_mode,
            ..OPTIONS
        };
        assert_eq!(titles(&project, QUERY, options.clone(), &[]), expected);
    }
    let included = SearchOptions {
        compile_mode: SearchCompileMode::Included,
        ..OPTIONS
    };
    assert!(titles(&project, "Draft", included.clone(), &[]).is_empty());
    assert!(titles(&project, "Trash", included.clone(), &[]).is_empty());
    assert_eq!(titles(&project, "Research", included.clone(), &[]), ["Research"]);
    for field in [SearchField::Title, SearchField::All] {
        let rows = titles(&project, "*", SearchOptions { field, ..OPTIONS }, &[]);
        assert!(rows.contains(&"Research"));
        assert!(!rows.contains(&"Draft"));
        assert!(!rows.contains(&"Trash"));
    }
}

#[test]
fn pscf_t04_overlapping_selection_and_media() {
    let mut project = fixture();
    let folder = &project.items[0].children[0];
    let selected = SearchOptions {
        selected_only: true,
        compile_mode: SearchCompileMode::Included,
        ..OPTIONS
    };
    assert_eq!(
        titles(
            &project,
            QUERY,
            selected,
            &[folder.id, folder.children[0].id]
        ),
        ["Probe match A"]
    );

    let mut media = item("Media witness", Kind::Text, true);
    media.attachments.push(crate::project::Attachment {
        name: "sample.pdf".into(),
        data_base64: String::new(),
    });
    assert_eq!(
        media.replaceable_media_kind(),
        Some(crate::project::ResearchMediaKind::Pdf)
    );
    let id = media.id;
    project.items[1].children.push(media);

    for (included, compile_mode, recursive, direct) in [
        (true, SearchCompileMode::Both, true, true),
        (true, SearchCompileMode::Included, false, true),
        (true, SearchCompileMode::Excluded, false, false),
        (false, SearchCompileMode::Both, true, true),
        (false, SearchCompileMode::Included, false, false),
        (false, SearchCompileMode::Excluded, true, true),
    ] {
        project.get_mut(id).unwrap().included = included;
        let options = SearchOptions {
            compile_mode,
            ..OPTIONS
        };
        assert_eq!(
            !titles(&project, "Media witness", options.clone(), &[]).is_empty(),
            recursive
        );
        let options = SearchOptions {
            selected_only: true,
            ..options.clone()
        };
        assert_eq!(
            !titles(&project, "Media witness", options.clone(), &[id]).is_empty(),
            direct
        );
    }
}

#[test]
fn pscf_t05_trash_filter_within_all_project_and_selection() {
    let project = fixture();
    for (compile_mode, expected) in [
        (SearchCompileMode::Included, "Probe match T"),
        (SearchCompileMode::Excluded, "Probe match U"),
    ] {
        for selected_only in [true, false] {
            let options = SearchOptions {
                compile_mode,
                selected_only,
                ..OPTIONS
            };
            let selection = [project.items[2].id, project.items[2].children[1].id];
            assert_eq!(titles(&project, expected, options.clone(), &selection), [expected]);
            assert!(titles(&project, "Trash", options.clone(), &selection).is_empty());
            let excluded = SearchOptions {
                exclude_trash: true,
                ..options.clone()
            };
            assert!(titles(&project, expected, excluded, &selection).is_empty());
        }
    }
}

#[test]
fn pscf_t06_invert_within_eligible_draft_candidates() {
    let project = fixture();
    let options = SearchOptions {
        scope: SearchScope::Draft,
        compile_mode: SearchCompileMode::Included,
        invert_results: true,
        ..OPTIONS
    };
    assert_eq!(titles(&project, QUERY, options.clone(), &[]), ["C", "G"]);
}
