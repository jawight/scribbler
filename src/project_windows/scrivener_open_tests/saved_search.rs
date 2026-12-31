use super::*;
use scribbler::{
    organization::CollectionKind,
    project_search::{SearchField, SearchMatch, SearchOptions},
};

struct SearchFixture {
    directory: PathBuf,
    package: PathBuf,
    manifest: PathBuf,
    source_files: Vec<(PathBuf, Vec<u8>)>,
    ids: Vec<Uuid>,
}

impl SearchFixture {
    fn new(items: &[(&str, &str, bool)], collections: &str) -> Self {
        let directory = std::env::temp_dir().join(format!("scribbler-ssci-{}", Uuid::new_v4()));
        let package = directory.join("Fixture.scriv");
        let manifest = package.join("Fixture.scrivx");
        let mut draft = String::new();
        let mut trash = String::new();
        let mut source_files = Vec::new();
        let mut ids = Vec::new();
        for &(title, body, in_trash) in items {
            let id = Uuid::new_v4();
            ids.push(id);
            let binder = if in_trash { &mut trash } else { &mut draft };
            binder.push_str(&format!(
                r#"<BinderItem UUID="{id}" Type="Text"><Title>{title}</Title></BinderItem>"#,
            ));
            let content = package
                .join("Files/Data")
                .join(id.to_string())
                .join("content.rtf");
            fs::create_dir_all(content.parent().unwrap()).unwrap();
            let bytes = format!(r"{{\rtf1\ansi {body}}}").into_bytes();
            fs::write(&content, &bytes).unwrap();
            source_files.push((content, bytes));
        }
        let [draft_id, research_id, trash_id] = std::array::from_fn::<_, 3, _>(|_| Uuid::new_v4());
        let xml = format!(
            r#"<ScrivenerProject Version="2.0"><Binder>
            <BinderItem UUID="{draft_id}" Type="DraftFolder"><Title>Draft</Title><Children>{draft}</Children></BinderItem>
            <BinderItem UUID="{research_id}" Type="ResearchFolder"><Title>Research</Title></BinderItem>
            <BinderItem UUID="{trash_id}" Type="TrashFolder"><Title>Trash</Title><Children>{trash}</Children></BinderItem>
            </Binder><Collections>{collections}</Collections></ScrivenerProject>"#,
        ).replace("__FIRST_ITEM_ID__", &ids[0].to_string());
        fs::write(&manifest, &xml).unwrap();
        source_files.push((manifest.clone(), xml.into_bytes()));
        Self {
            directory,
            package,
            manifest,
            source_files,
            ids,
        }
    }

    fn assert_source_unchanged(&self) {
        for (path, expected) in &self.source_files {
            assert_eq!(&fs::read(path).unwrap(), expected);
        }
    }
}

impl Drop for SearchFixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.directory).unwrap();
    }
}

fn open_search_fixture(path: &Path) -> (ProjectWindows, egui::Context) {
    let ctx = egui::Context::default();
    let mut host = ProjectWindows::new(Workspace::blank());
    host.root.startup = true;
    open(&mut host, path, &ctx);
    (host, ctx)
}

fn named(title: &str, settings: &str) -> String {
    format!(r#"<Collection Type="SavedSearch"><Title>{title}</Title>{settings}</Collection>"#)
}

fn any(query: &str) -> String {
    format!(
        r#"<SearchSettings Operator="Any" Type="All" CaseSensitive="No" IgnoreDiacritics="No">{query}</SearchSettings>"#,
    )
}

fn open_and_compare(
    workspace: &mut Workspace,
    id: Uuid,
    query: &str,
    options: SearchOptions,
    expected: &[Uuid],
) {
    workspace.activate_saved_search(id);
    assert_eq!(workspace.search.query, query);
    assert_eq!(workspace.search.options, options);
    assert_eq!(workspace.search.member_ids(&workspace.project), expected);
    workspace.set_sidebar_collection(None);
    workspace.search.query = query.into();
    workspace.search.options = options;
    workspace.refresh_project_search(true);
    assert_eq!(workspace.search.member_ids(&workspace.project), expected);
    workspace.activate_saved_search(id);
}

fn collection_ids(workspace: &Workspace) -> Vec<Uuid> {
    workspace
        .project
        .organization_state
        .as_ref()
        .unwrap()
        .collections()
        .iter()
        .filter(|collection| matches!(collection.kind, CollectionKind::Search { .. }))
        .map(|collection| collection.id)
        .collect()
}

#[test]
fn ssci_01_package_and_manifest_restore_live_all_field_search() {
    let fixture = SearchFixture::new(
        &[
            ("winter", "other", false),
            ("other", "blue", false),
            ("other", "other", false),
            ("other", "winter", true),
        ],
        &named("Colors", &any("winter blue")),
    );
    for path in [&fixture.package, &fixture.manifest] {
        let (mut host, _) = open_search_fixture(path);
        let ids = collection_ids(&host.root);
        assert_eq!(ids.len(), 1);
        let organization = host.root.project.organization_state.as_ref().unwrap();
        assert_eq!(organization.collection(ids[0]).unwrap().name, "Colors");
        assert!(organization.search_results.is_none());
        open_and_compare(
            &mut host.root,
            ids[0],
            "winter blue",
            SearchOptions::factory(),
            &[fixture.ids[0], fixture.ids[1], fixture.ids[3]],
        );
        fixture.assert_source_unchanged();
    }
}

#[test]
fn ssci_02_exact_title_search_restores_flags_and_excludes_trash() {
    let fixture = SearchFixture::new(
        &[
            ("Ruby Café", "other", false),
            ("ruby Café", "other", false),
            ("Ruby old Café", "other", false),
            ("Ruby Café", "other", true),
            ("other", "Ruby Cafe", false),
        ],
        &named(
            "Cafés",
            r#"<SearchSettings Operator="Exact" Type="Title" CaseSensitive="Yes" IgnoreDiacritics="Yes" ExcludeTrash="Yes">Ruby Cafe</SearchSettings>"#,
        ),
    );
    let (mut host, _) = open_search_fixture(&fixture.package);
    let id = collection_ids(&host.root)[0];
    open_and_compare(
        &mut host.root,
        id,
        "Ruby Cafe",
        SearchOptions {
            field: SearchField::Title,
            mode: SearchMatch::ExactPhrase,
            case_sensitive: true,
            ignore_diacritics: true,
            exclude_trash: true,
            ..SearchOptions::default()
        },
        &fixture.ids[..1],
    );
}

#[test]
fn ssci_03_empty_search_refreshes_and_survives_native_reopen() {
    let fixture = SearchFixture::new(&[("other", "other", false)], &named("Live", &any("match")));
    let (mut host, ctx) = open_search_fixture(&fixture.package);
    let id = collection_ids(&host.root)[0];
    open_and_compare(&mut host.root, id, "match", SearchOptions::factory(), &[]);
    host.root.project.get_mut(fixture.ids[0]).unwrap().text = "match".into();
    host.root.edited();
    host.root.refresh_project_search(true);
    assert_eq!(host.root.search.member_ids(&host.root.project), fixture.ids);

    let destination = fixture.directory.join("Converted.scbr");
    assert!(host.root.save_project_with_destination(
        false,
        SaveMode::Manual { snapshots: false },
        |_| Some(destination.clone())
    ));
    assert!(host.root.close_project(&ctx, ViewportId::ROOT));
    open(&mut host, &destination, &ctx);
    assert_eq!(collection_ids(&host.root), [id]);
    assert_eq!(
        host.root
            .project
            .organization_state
            .as_ref()
            .unwrap()
            .collection(id)
            .unwrap()
            .name,
        "Live"
    );
    assert_eq!(host.root.search.query, "match");
    assert_eq!(host.root.search.options, SearchOptions::factory());
    assert_eq!(host.root.search.member_ids(&host.root.project), fixture.ids);
    host.root.project.get_mut(fixture.ids[0]).unwrap().text = "other".into();
    host.root.refresh_project_search(true);
    assert!(host.root.search.member_ids(&host.root.project).is_empty());
}

#[test]
fn ssci_04_duplicate_titles_keep_separate_identities_and_recent_is_skipped() {
    let standard = format!(
        r#"<Collection ID="{}" Type="Arbitrary"><Title>Fixed</Title><BinderUUIDs>__FIRST_ITEM_ID__</BinderUUIDs></Collection>"#,
        Uuid::new_v4()
    );
    let fixture = SearchFixture::new(
        &[("first", "other", false), ("second", "other", false)],
        &format!(
            "{}{}<Collection Type=\"RecentSearch\">{}</Collection>{standard}",
            named("Same", &any("first")),
            named("Same", &any("second")),
            any("other")
        ),
    );
    let (mut host, _) = open_search_fixture(&fixture.package);
    let ids = collection_ids(&host.root);
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1]);
    let organization = host.root.project.organization_state.as_ref().unwrap();
    assert!(organization.search_results.is_none());
    for id in &ids {
        assert_eq!(organization.collection(*id).unwrap().name, "Same");
    }
    open_and_compare(
        &mut host.root,
        ids[0],
        "first",
        SearchOptions::factory(),
        &fixture.ids[..1],
    );
    open_and_compare(
        &mut host.root,
        ids[1],
        "second",
        SearchOptions::factory(),
        &fixture.ids[1..],
    );
    let organization = host.root.project.organization_state.as_mut().unwrap();
    organization.rename_collection(ids[0], "Renamed").unwrap();
    assert_eq!(organization.collection(ids[1]).unwrap().name, "Same");
    open_and_compare(
        &mut host.root,
        ids[1],
        "second",
        SearchOptions::factory(),
        &fixture.ids[1..],
    );

    let organization = host.root.project.organization_state.as_ref().unwrap();
    assert_eq!(organization.collections().len(), 3);
    let fixed = organization
        .collections()
        .iter()
        .find(|collection| collection.name == "Fixed")
        .unwrap();
    assert_eq!(
        fixed.kind,
        CollectionKind::Standard {
            items: vec![fixture.ids[0]]
        }
    );
}

#[test]
fn ssci_05_bad_definitions_warn_without_creating_collections() {
    for (settings, reason) in [
        (String::new(), "missing SearchSettings"),
        (any(""), "missing or blank query"),
        (any(" "), "missing or blank query"),
        (
            any("other").replace("Operator=\"Any\"", "Operator=\"Regex\""),
            "unsupported Operator",
        ),
        (
            any("other").replace("Type=\"All\"", "Type=\"Notes\""),
            "unsupported Type",
        ),
        (
            any("other").replace("CaseSensitive=\"No\"", "CaseSensitive=\"False\""),
            "invalid CaseSensitive",
        ),
        (
            any("other").replace(" CaseSensitive=\"No\"", ""),
            "missing CaseSensitive",
        ),
        (
            any("other").replace(" Type=", " SelectedOnly=\"Yes\" Type="),
            "unsupported search setting SelectedOnly",
        ),
    ] {
        let fixture = SearchFixture::new(
            &[("other", "other", false)],
            &format!(
                "{}{}",
                named("Broken", &settings),
                named("Good", &any("other"))
            ),
        );
        let (mut host, _) = open_search_fixture(&fixture.package);
        let warning = host.root.problem.as_deref().unwrap();
        assert!(
            warning.contains("Broken") && warning.contains(reason),
            "{warning}"
        );
        let ids = collection_ids(&host.root);
        assert_eq!(ids.len(), 1);
        assert_eq!(
            host.root
                .project
                .organization_state
                .as_ref()
                .unwrap()
                .collections()
                .len(),
            1
        );
        open_and_compare(
            &mut host.root,
            ids[0],
            "other",
            SearchOptions::factory(),
            &fixture.ids,
        );
    }
}

#[test]
fn ssci_06_query_preserves_decoded_punctuation_and_project_search_grammar() {
    let fixture = SearchFixture::new(
        &[
            ("other", "red blue", false),
            ("other", "red then blue", false),
            ("other", "red blue green", false),
        ],
        &named("Phrase", &any(" &quot;red blue&quot; -green ")),
    );
    let (mut host, _) = open_search_fixture(&fixture.manifest);
    let id = collection_ids(&host.root)[0];
    open_and_compare(
        &mut host.root,
        id,
        " \"red blue\" -green ",
        SearchOptions::factory(),
        &fixture.ids[..1],
    );
}
