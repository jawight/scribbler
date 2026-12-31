use super::*;
use scribbler::{
    compile::CompilePreset,
    rich_text::{AnnotationKind, FormatChange, RevisionLevel, TextColor},
    scriptwriting::{Element, ScriptDocument},
};
use std::{fs, path::Path};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!("final-draft-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn write(&self, name: &str, content: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, content).unwrap();
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn final_draft_interchange_a01_single_import_and_markers() {
    let fixture = Fixture::new();
    let path = fixture.write(
        "Pages.fdx",
        r##"<FinalDraft DocumentType="Script"><Content>
          <Paragraph Type="Scene Heading"><Text>INT. STUDIO</Text></Paragraph>
          <Paragraph Type="Action"><Text Background="#FFFFBBBB0000" Style="Bold+Underline">A light</Text><Text>.</Text>
            <ScriptNote Range="2,7"><Paragraph><Text>Dim slowly</Text></Paragraph></ScriptNote>
          </Paragraph>
          <Paragraph Type="Character"><Text>ADA</Text></Paragraph>
          <Paragraph Type="Dialogue"><Text RevisionID="3" Color="#000000000000" Style="Italic">Ready?</Text></Paragraph>
          <Paragraph Type="Unsupported"><Text>Unknown</Text></Paragraph>
        </Content></FinalDraft>"##,
    );
    let mut workspace = Workspace::blank();
    workspace.preferences.revisions.colors[0] = TextColor::rgb(1, 23, 45);
    let count = workspace.project.items[0].children.len();
    workspace.import_paths(&[path]);
    assert!(workspace.problem.is_none());
    assert_eq!(workspace.project.items[0].children.len(), count + 1);
    let item = workspace.project.get(workspace.selected.unwrap()).unwrap();
    assert_eq!(item.title, "Pages");
    assert_eq!(item.text, "INT. STUDIO\nA light.\nADA\nReady?");
    let script = item.script.as_ref().unwrap();
    assert_eq!(
        (0..4).map(|index| script.kind(index)).collect::<Vec<_>>(),
        [
            Element::Scene,
            Element::Action,
            Element::Character,
            Element::Dialogue
        ],
    );
    let rich = item.rich_text.as_ref().unwrap();
    let highlighted = rich.format_at(item.text.find("A light").unwrap());
    assert_eq!(highlighted.highlight, Some(TextColor::rgb(255, 187, 0)));
    assert!(highlighted.bold && highlighted.underline);
    let revised = rich.format_at(item.text.find("Ready?").unwrap());
    assert!(revised.italic);
    assert_eq!(
        revised.foreground,
        Some(workspace.preferences.revisions.color(RevisionLevel::First))
    );
    let [note] = rich.annotations() else {
        panic!("Expected one script note")
    };
    assert_eq!(note.kind, AnnotationKind::Comment);
    assert_eq!(note.body, "Dim slowly");
    assert_eq!(&item.text[note.range.clone()], "light");
}

#[test]
fn final_draft_interchange_a02_split_scenes_and_additional_elements() {
    let fixture = Fixture::new();
    let path = fixture.write(
        "Boundaries.fdx",
        r#"<FinalDraft DocumentType="Script"><Content>
          <Paragraph Type="Action"><Text>Prelude</Text></Paragraph>
          <Paragraph Type="Scene Heading"><Text>INT. STUDIO</Text><SceneProperties Title="Studio"><Summary>Lights rise.</Summary></SceneProperties></Paragraph>
          <Paragraph Type="Character"><Text>ADA</Text></Paragraph>
          <Paragraph Type="Character"><Text>JO</Text></Paragraph>
          <Paragraph Type="Dialogue"><Text>Hello.</Text></Paragraph>
          <Paragraph Type="Scene Heading"><Text>EXT. FIELD</Text><SceneProperties Title="Field"/></Paragraph>
          <Paragraph Type="Scene Heading"><Text></Text></Paragraph>
          <Paragraph Type="Scene Heading"><Text>EXT. FIELD</Text><SceneProperties><Title>Field again</Title><Synopsis>Sunset.</Synopsis></SceneProperties></Paragraph>
          <Paragraph Type="Character"><Text>ADA</Text></Paragraph>
        </Content></FinalDraft>"#,
    );
    for additional in [None, Some(Element::Character)] {
        let mut workspace = Workspace::blank();
        let count = workspace.project.items[0].children.len();
        workspace.import_paths_with_mode(
            std::slice::from_ref(&path),
            interchange::FinalDraftImport::Split { additional },
        );
        assert!(workspace.problem.is_none());
        let items = &workspace.project.items[0].children[count..];
        let observed = items
            .iter()
            .map(|item| {
                (
                    item.title.as_str(),
                    item.synopsis.as_deref(),
                    item.text.as_str(),
                )
            })
            .collect::<Vec<_>>();
        let mut expected = vec![("Prelude", None, "Prelude")];
        if additional.is_some() {
            expected.extend([
                ("Studio", Some("Lights rise."), "INT. STUDIO"),
                ("ADA", None, "ADA"),
                ("JO", None, "JO\nHello."),
            ]);
        } else {
            expected.push((
                "Studio",
                Some("Lights rise."),
                "INT. STUDIO\nADA\nJO\nHello.",
            ));
        }
        expected.extend([("Field", None, "EXT. FIELD"), ("Boundaries", None, "")]);
        if additional.is_some() {
            expected.extend([
                ("Field again", Some("Sunset."), "EXT. FIELD"),
                ("ADA", None, "ADA"),
            ]);
        } else {
            expected.push(("Field again", Some("Sunset."), "EXT. FIELD\nADA"));
        }
        assert_eq!(observed, expected);
        assert_eq!(items[1].script.as_ref().unwrap().kind(0), Element::Scene);
    }
}

#[test]
fn final_draft_interchange_a03_individual_export_and_compile_notes() {
    let fixture = Fixture::new();
    let mut workspace = Workspace::blank();
    workspace.preferences.revisions.colors[1] = TextColor::rgb(6, 12, 18);
    let revisions = workspace.preferences.revisions;
    let draft = workspace.project.items[0].id;
    let mut first = Item::new("Studio", Kind::Text);
    let first_id = first.id;
    let (script, text) = ScriptDocument::from_fountain(".INT. STUDIO\n@ADA\nHello & goodbye");
    first.script = Some(script);
    first.text = text;
    let rich = first.rich_text.get_or_insert_with(Default::default);
    let start = first.text.find("Hello").unwrap();
    rich.apply(
        &first.text,
        start..start + 5,
        FormatChange::Highlight(Some(TextColor::rgb(200, 180, 60))),
    );
    rich.apply(
        &first.text,
        start..start + 5,
        FormatChange::Foreground(Some(revisions.color(RevisionLevel::Second))),
    );
    rich.add_annotation(
        &first.text,
        start..start + 5,
        AnnotationKind::Comment,
        "Perform softly",
    )
    .unwrap();
    rich.add_annotation(
        &first.text,
        start + 8..first.text.len(),
        AnnotationKind::Footnote,
        "Closing line",
    )
    .unwrap();
    let make_script = |title, source| {
        let mut item = Item::new(title, Kind::Text);
        let (script, body) = ScriptDocument::from_fountain(source);
        item.script = Some(script);
        item.text = body;
        item
    };
    first.children.push(make_script("Take", ".EXT. LOT"));
    let second = make_script("Field", ".EXT. FIELD\n!Rain falls");
    let second_id = second.id;
    assert!(workspace.project.insert(first, draft, None));
    assert!(workspace.project.insert(second, draft, None));
    let ids = [first_id, second_id];
    let all = fixture.0.join("All");
    let selected = fixture.0.join("Selected");
    let default = interchange::FinalDraftExportOptions::default();
    let plan = interchange::FinalDraftExportPlan::new(&workspace.project, &ids, default).unwrap();
    plan.write(&all, revisions).unwrap();
    assert_eq!(
        plan.write(&all, revisions).unwrap_err().kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert!(all.join("Take.fdx").is_file());
    assert!(all.join("Field.fdx").is_file());
    let options = interchange::FinalDraftExportOptions {
        include_subdocuments: false,
        ..default
    };
    interchange::FinalDraftExportPlan::new(&workspace.project, &ids, options)
        .unwrap()
        .write(&selected, revisions)
        .unwrap();
    assert_eq!(fs::read_dir(&selected).unwrap().count(), 2);
    assert!(selected.join("Field.fdx").is_file());
    assert!(!selected.join("Take.fdx").exists());
    let hierarchy = fixture.0.join("Hierarchy");
    let options = interchange::FinalDraftExportOptions {
        recreate_hierarchy: true,
        ..default
    };
    interchange::FinalDraftExportPlan::new(&workspace.project, &ids, options)
        .unwrap()
        .write(&hierarchy, revisions)
        .unwrap();
    assert!(hierarchy.join("Studio/Take.fdx").is_file());

    let path = all.join("Studio.fdx");
    let contents = fs::read_to_string(&path).unwrap();
    let xml = roxmltree::Document::parse(&contents).unwrap();
    let types = xml
        .root_element()
        .children()
        .find(|node| node.has_tag_name("Content"))
        .unwrap()
        .children()
        .filter_map(|node| node.attribute("Type"))
        .collect::<Vec<_>>();
    assert_eq!(types, ["Scene Heading", "Character", "Dialogue"]);
    let run = xml
        .descendants()
        .find(|node| node.text() == Some("Hello"))
        .unwrap();
    assert_eq!(run.attribute("RevisionID"), Some("2"));
    assert_eq!(run.attribute("Background"), Some("#C8C8B4B43C3C"));
    let mut disposable = Workspace::blank();
    disposable.preferences.revisions = revisions;
    disposable.import_paths(&[path, all.join("Field.fdx")]);
    assert!(disposable.problem.is_none());
    let [_, studio, field] = disposable.project.items[0].children.as_slice() else {
        panic!("Expected two imports")
    };
    assert_eq!(studio.text, "INT. STUDIO\nADA\nHello & goodbye");
    assert_eq!(field.text, "EXT. FIELD\nRain falls");
    let rich = studio.rich_text.as_ref().unwrap();
    assert_eq!(
        rich.format_at(start).foreground,
        Some(revisions.color(RevisionLevel::First))
    );
    assert_eq!(
        rich.format_at(start).highlight,
        Some(TextColor::rgb(200, 180, 60))
    );
    assert_eq!(
        rich.annotations()
            .iter()
            .map(|note| (note.kind, note.body.as_str()))
            .collect::<Vec<_>>(),
        [
            (AnnotationKind::Comment, "Perform softly"),
            (AnnotationKind::Comment, "Closing line"),
        ]
    );

    workspace.compile_settings.format = CompileFormat::FinalDraft;
    for (omit_comments, omit_footnotes, expected) in [
        (false, false, vec!["Perform softly", "Closing line"]),
        (true, false, vec!["Closing line"]),
        (false, true, vec!["Perform softly"]),
    ] {
        workspace.compile_settings.omit_comments = omit_comments;
        workspace.compile_settings.omit_footnotes = omit_footnotes;
        let path = fixture.0.join("Compiled.fdx");
        workspace.compile_to(&ids, &path).unwrap();
        let contents = fs::read_to_string(&path).unwrap();
        let xml = roxmltree::Document::parse(&contents).unwrap();
        let bodies = xml
            .descendants()
            .filter(|node| node.has_tag_name("ScriptNote"))
            .flat_map(|node| {
                node.descendants()
                    .filter(|node| node.is_text())
                    .filter_map(|node| node.text())
            })
            .collect::<Vec<_>>();
        assert_eq!(bodies, expected);
    }
}

#[test]
fn final_draft_interchange_a04_rejected_import_keeps_project() {
    let fixture = Fixture::new();
    let mut workspace = Workspace::blank();
    let existing = workspace.project.items[0].children[0].id;
    workspace.project.get_mut(existing).unwrap().text = "Existing draft".into();
    let before = serde_json::to_value(&workspace.project).unwrap();
    for (name, content, diagnostic) in [
        (
            "Truncated.fdx",
            "<FinalDraft><Content>",
            "Invalid Final Draft XML",
        ),
        (
            "Unrelated.fdx",
            "<Other><Content/></Other>",
            "Expected a Final Draft script",
        ),
        (
            "Unknown.fdx",
            r#"<FinalDraft><Content><Paragraph Type="Unknown"><Text>Text</Text></Paragraph></Content></FinalDraft>"#,
            "no usable screenplay text",
        ),
    ] {
        let path = fixture.write(name, content);
        for mode in [
            interchange::FinalDraftImport::Single,
            interchange::FinalDraftImport::Split { additional: None },
        ] {
            workspace.import_paths_with_mode(std::slice::from_ref(&path), mode);
            assert!(workspace.problem.take().unwrap().contains(diagnostic));
            assert_eq!(serde_json::to_value(&workspace.project).unwrap(), before);
        }
    }
}

fn screenplay_fixture() -> Workspace {
    let mut workspace = Workspace::blank();
    workspace.project.items[0].children.clear();
    workspace
        .compile_settings
        .switch_output(CompileFormat::FinalDraft);
    workspace
        .compile_settings
        .set_preset(CompilePreset::ScriptOrScreenplay);
    workspace
}

fn add_screenplay_item(workspace: &mut Workspace, title: &str, body: &str, script: bool) -> Uuid {
    let mut item = Item::new(title, Kind::Text);
    if script {
        let (script, text) = ScriptDocument::from_fountain(body);
        item.script = Some(script);
        item.text = text;
    } else {
        item.text = body.into();
    }
    let id = item.id;
    assert!(
        workspace
            .project
            .insert(item, workspace.project.items[0].id, None)
    );
    id
}

fn read_screenplay(workspace: &Workspace, fixture: &Fixture) -> String {
    let path = fixture.0.join("Compile.fdx");
    workspace
        .compile_to(&workspace.default_compile_selection(), &path)
        .unwrap();
    fs::read_to_string(path).unwrap()
}

fn screenplay_body<'a, 'input>(xml: &'a roxmltree::Document<'input>) -> Vec<(&'a str, String)> {
    xml.root_element()
        .children()
        .find(|node| node.has_tag_name("Content"))
        .unwrap()
        .children()
        .filter(|node| node.has_tag_name("Paragraph"))
        .map(|paragraph| {
            (
                paragraph.attribute("Type").unwrap(),
                paragraph
                    .children()
                    .filter(|node| node.has_tag_name("Text"))
                    .filter_map(|node| node.text())
                    .collect(),
            )
        })
        .collect()
}

#[test]
fn fdx_c_t01_catalog_and_saved_selections() {
    use scribbler::compile::{CustomFormat, CustomFormatScope};

    let mut workspace = screenplay_fixture();
    let settings = &mut workspace.compile_settings;
    let types = [Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()];
    settings.set_preset(CompilePreset::Default);
    settings.set_section_type_layout(types[0], Some(SectionLayout::TitleAndText));
    let compatible =
        CustomFormat::from_preset("FDX custom".into(), CompilePreset::Default, settings);
    let incompatible =
        CustomFormat::from_preset("Print custom".into(), CompilePreset::Manuscript, settings);
    let compatible = settings
        .store_custom_format(None, CustomFormatScope::Project, compatible)
        .unwrap();
    let incompatible = settings
        .store_custom_format(None, CustomFormatScope::Project, incompatible)
        .unwrap();
    assert!(settings.select_custom_format(compatible));
    assert!(!settings.select_custom_format(incompatible));
    assert_eq!(
        settings.format.presets(),
        &[CompilePreset::Default, CompilePreset::ScriptOrScreenplay]
    );
    settings.switch_output(CompileFormat::PlainText);
    settings.set_preset(CompilePreset::PlainTextScreenplay);
    settings.switch_output(CompileFormat::FinalDraft);
    settings.set_preset(CompilePreset::ScriptOrScreenplay);
    let layouts = [
        SectionLayout::Text,
        SectionLayout::TextOnNewPage,
        SectionLayout::ScriptTitlePage,
    ];
    assert_eq!(settings.rich_section_layouts(), Some(layouts.as_slice()));
    for (kind, layout) in types.into_iter().zip(layouts) {
        settings.set_section_type_layout(kind, Some(layout));
    }
    workspace.save_compile_settings();
    let mut reopened = Workspace::blank();
    reopened.project =
        serde_json::from_slice(&serde_json::to_vec(&workspace.project).unwrap()).unwrap();
    reopened.restore_compile_settings();
    let settings = &mut reopened.compile_settings;
    assert_eq!(settings.preset(), CompilePreset::ScriptOrScreenplay);
    assert_eq!(
        types.map(|kind| settings.section_type_layout(kind).unwrap()),
        layouts
    );
    settings.set_preset(CompilePreset::Default);
    assert_eq!(
        settings.section_type_layout(types[0]),
        Some(SectionLayout::TitleAndText)
    );
    settings.set_preset(CompilePreset::ScriptOrScreenplay);
    assert_eq!(
        types.map(|kind| settings.section_type_layout(kind).unwrap()),
        layouts
    );
    settings.switch_output(CompileFormat::PlainText);
    assert_eq!(settings.preset(), CompilePreset::PlainTextScreenplay);
    settings.switch_output(CompileFormat::FinalDraft);
    assert_eq!(settings.preset(), CompilePreset::ScriptOrScreenplay);
}

#[test]
fn fdx_c_t02_scope_title_page_and_layout_breaks() {
    let fixture = Fixture::new();
    let mut workspace = screenplay_fixture();
    let cover = add_screenplay_item(
        &mut workspace,
        "Binder cover",
        "Separate title marker",
        false,
    );
    let first = add_screenplay_item(
        &mut workspace,
        "Binder first",
        ".INT. ONE\n!First action",
        true,
    );
    let excluded = add_screenplay_item(&mut workspace, "Binder excluded", "Excluded marker", false);
    workspace.project.get_mut(excluded).unwrap().included = false;
    let second = add_screenplay_item(
        &mut workspace,
        "Binder second",
        ".EXT. TWO\n@ADA\nSecond dialogue",
        true,
    );
    let third = add_screenplay_item(&mut workspace, "Binder third", ".INT. THREE", true);
    let last = add_screenplay_item(&mut workspace, "Binder last", "After layout break", false);
    let first_item = workspace.project.get_mut(first).unwrap();
    first_item.synopsis = Some("Synopsis marker".into());
    first_item.notes = Some("Document notes marker".into());
    for (id, layout) in [
        (first, SectionLayout::Text),
        (second, SectionLayout::TextOnNewPage),
        (third, SectionLayout::ScriptTitlePage),
    ] {
        workspace
            .compile_settings
            .section_layouts
            .insert(id, layout);
    }
    let normal = vec![
        ("Scene Heading", "INT. ONE".to_owned()),
        ("Action", "First action".into()),
        ("Scene Heading", "EXT. TWO".into()),
        ("Character", "ADA".into()),
        ("Dialogue", "Second dialogue".into()),
        ("Scene Heading", "INT. THREE".into()),
        ("Action", "After layout break".into()),
    ];
    for enabled in [false, true] {
        workspace.compile_settings.fdx_first_document_title_page = enabled;
        let raw = read_screenplay(&workspace, &fixture);
        let xml = roxmltree::Document::parse(&raw).unwrap();
        let expected = if enabled {
            normal.clone()
        } else {
            [
                vec![("Action", "Separate title marker".into())],
                normal.clone(),
            ]
            .concat()
        };
        assert_eq!(screenplay_body(&xml), expected);
        let title_page = xml
            .root_element()
            .children()
            .find(|node| node.has_tag_name("TitlePage"));
        assert_eq!(title_page.is_some(), enabled);
        if let Some(page) = title_page {
            assert!(
                page.descendants()
                    .any(|node| node.is_text() && node.text() == Some("Separate title marker"))
            );
        }
        assert!(!raw.contains("Excluded marker"));
        assert!(!raw.contains("Binder "));
        assert!(!raw.contains("Synopsis marker"));
        assert!(!raw.contains("Document notes marker"));
        assert_eq!(
            xml.descendants()
                .filter(|node| node.attribute("StartsNewPage") == Some("Yes"))
                .map(|node| node.first_element_child().unwrap().text().unwrap())
                .collect::<Vec<_>>(),
            ["EXT. TWO", "INT. THREE", "After layout break"]
        );
    }
    for id in [cover, last] {
        workspace.project.get_mut(id).unwrap().included = false;
    }
    assert!(!read_screenplay(&workspace, &fixture).contains("<TitlePage>"));
}

#[test]
fn fdx_title_page_treats_saved_draft_root_as_whole_draft() {
    let fixture = Fixture::new();
    let mut workspace = screenplay_fixture();
    let draft = workspace.project.items[0].id;
    add_screenplay_item(&mut workspace, "Cover", "Title page marker", false);
    let mut subgroup = Item::new("Act one", Kind::Folder);
    let subgroup_id = subgroup.id;
    let mut child = Item::new("Opening", Kind::Text);
    child.text = "Subgroup body marker".into();
    subgroup.children.push(child);
    assert!(workspace.project.insert(subgroup, draft, None));
    workspace.compile_settings.fdx_first_document_title_page = true;

    let whole_draft = read_screenplay(&workspace, &fixture);
    assert!(whole_draft.contains("<TitlePage>"));
    assert!(whole_draft.contains("Title page marker"));

    for (scope, allows_title_page) in [(Some(draft), true), (Some(subgroup_id), false)] {
        workspace.compile_settings.scope = scope;
        workspace.save_compile_settings();
        workspace.restore_compile_settings();
        assert_eq!(workspace.compile_settings.scope, scope);
        assert_eq!(
            workspace
                .compile_settings
                .fdx_allows_title_page(&workspace.project),
            allows_title_page
        );
        let output = read_screenplay(&workspace, &fixture);
        if allows_title_page {
            assert_eq!(output, whole_draft);
        } else {
            let xml = roxmltree::Document::parse(&output).unwrap();
            assert!(!output.contains("<TitlePage>"));
            assert!(!output.contains("Title page marker"));
            assert_eq!(
                screenplay_body(&xml),
                [("Action", String::from("Subgroup body marker"))]
            );
        }
    }
}

#[test]
fn fdx_c_t03_independent_scene_metadata() {
    let fixture = Fixture::new();
    let mut workspace = screenplay_fixture();
    let title = "Rock & \"Roll\"";
    let synopsis = "Anything & \"Everything\"";
    let item = add_screenplay_item(
        &mut workspace,
        title,
        ".INT. FIRST\n!Walk.\n.EXT. SECOND",
        true,
    );
    workspace.project.get_mut(item).unwrap().synopsis = Some(synopsis.into());
    let no_scene = add_screenplay_item(&mut workspace, "No scene title", "!Wait.", true);
    workspace.project.get_mut(no_scene).unwrap().synopsis = Some("No scene summary".into());
    for (titles, summaries) in [(false, false), (true, false), (false, true), (true, true)] {
        workspace.compile_settings.fdx_scene_titles = titles;
        workspace.compile_settings.fdx_scene_summaries = summaries;
        let raw = read_screenplay(&workspace, &fixture);
        let xml = roxmltree::Document::parse(&raw).unwrap();
        assert_eq!(
            screenplay_body(&xml),
            [
                ("Scene Heading", "INT. FIRST".into()),
                ("Action", "Walk.".into()),
                ("Scene Heading", "EXT. SECOND".into()),
                ("Action", "Wait.".into()),
            ]
        );
        let values = |tag| {
            xml.descendants()
                .find(|node| node.has_tag_name(tag))
                .and_then(|node| node.text())
        };
        assert_eq!(values("Title"), titles.then_some(title));
        assert_eq!(values("Summary"), summaries.then_some(synopsis));
        let metadata = xml
            .descendants()
            .filter(|node| node.has_tag_name("SceneProperties"))
            .collect::<Vec<_>>();
        assert_eq!(metadata.len(), usize::from(titles || summaries));
        if let Some(node) = metadata.first() {
            assert_eq!(
                node.parent().unwrap().first_element_child().unwrap().text(),
                Some("INT. FIRST")
            );
        }
    }
}

#[test]
fn fdx_c_t04_independent_notes_revisions_and_sentence_breaks() {
    let fixture = Fixture::new();
    let mut workspace = screenplay_fixture();
    let id = add_screenplay_item(
        &mut workspace,
        "Notes",
        ".INT. NOTES\n!Action. Inline marker\n@ADA\nDialogue.",
        true,
    );
    let color = TextColor::rgb(17, 34, 51);
    workspace.preferences.revisions.colors[0] = color;
    let item = workspace.project.get_mut(id).unwrap();
    let rich = item.rich_text.get_or_insert_with(Default::default);
    let action = item.text.find("Action").unwrap();
    let dialogue = item.text.find("Dialogue").unwrap();
    let inline = item.text.find(" Inline marker").unwrap();
    rich.apply(
        &item.text,
        action..action + 6,
        FormatChange::Foreground(Some(color)),
    );
    for (range, kind, body) in [
        (
            action..action + 6,
            AnnotationKind::Footnote,
            "Footnote marker",
        ),
        (
            dialogue..dialogue + 8,
            AnnotationKind::Comment,
            "Comment marker",
        ),
        (inline..inline + 14, AnnotationKind::InlineAnnotation, ""),
    ] {
        rich.add_annotation(&item.text, range, kind, body).unwrap();
    }
    for (omit_feet, omit_comments, revisions, sentence_breaks) in [
        (false, false, None, None),
        (true, false, None, None),
        (false, true, None, None),
        (false, false, Some(false), None),
        (false, false, None, Some(false)),
    ] {
        let settings = &mut workspace.compile_settings;
        settings.omit_footnotes = omit_feet;
        settings.omit_comments = omit_comments;
        settings.fdx_screenplay_revisions = revisions;
        settings.fdx_keep_sentences_together = sentence_breaks;
        let raw = read_screenplay(&workspace, &fixture);
        let xml = roxmltree::Document::parse(&raw).unwrap();
        assert_eq!(
            screenplay_body(&xml),
            [
                ("Scene Heading", "INT. NOTES".into()),
                ("Action", "Action.".into()),
                ("Character", "ADA".into()),
                ("Dialogue", "Dialogue.".into()),
            ]
        );
        let notes = xml
            .descendants()
            .filter(|node| node.has_tag_name("ScriptNote"))
            .map(|node| {
                (
                    node.descendants()
                        .find_map(|child| child.is_text().then(|| child.text()).flatten())
                        .unwrap(),
                    node.attribute("Range"),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            notes.contains(&("Footnote marker", Some("0,6"))),
            !omit_feet
        );
        assert_eq!(
            notes.contains(&("Comment marker", Some("0,8"))),
            !omit_comments
        );
        assert_eq!(
            notes
                .iter()
                .any(|(body, range)| body.trim() == "Inline marker" && range.is_none()),
            !omit_comments
        );
        assert_eq!(
            xml.descendants().any(|node| node.has_tag_name("Revision")
                && node.attribute("Color") == Some("#111122223333")),
            revisions.unwrap_or(true)
        );
        assert_eq!(
            xml.descendants()
                .any(|node| node.attribute("RevisionID") == Some("1")),
            revisions.unwrap_or(true)
        );
        assert_eq!(
            xml.descendants()
                .find(|node| node.has_tag_name("PageLayout"))
                .unwrap()
                .attribute("BreakDialogueAndActionAtSentences"),
            Some(if sentence_breaks.unwrap_or(true) {
                "Yes"
            } else {
                "No"
            })
        );
    }
}

#[test]
fn fdx_c_t05_cancel_failure_and_retry() {
    let fixture = Fixture::new();
    let mut workspace = screenplay_fixture();
    let id = add_screenplay_item(&mut workspace, "Retry", ".INT. RETRY", true);
    let path = fixture.0.join("Retry.fdx");
    let fail = fixture.0.join("Missing/Retry.fdx");
    let confirm = |_: &Path| panic!("No replacement expected");
    workspace.compile_open_after_export = false;
    workspace.finish_compile_export(&[id], None, confirm, |_, _| unreachable!());
    assert!(!path.exists());
    assert!(workspace.problem.is_none());
    workspace.finish_compile_export(
        &[id],
        Some(fail.clone()),
        |_| unreachable!(),
        |_, _| unreachable!(),
    );
    assert!(!fail.exists());
    assert!(
        workspace
            .problem
            .as_deref()
            .unwrap()
            .starts_with("Could not export the document.")
    );
    assert_eq!(workspace.project.get(id).unwrap().text, "INT. RETRY");
    workspace.problem = None;
    workspace.finish_compile_export(
        &[id],
        Some(path.clone()),
        |_| unreachable!(),
        |_, _| unreachable!(),
    );
    assert!(workspace.problem.is_none());
    let raw = fs::read_to_string(path).unwrap();
    let xml = roxmltree::Document::parse(&raw).unwrap();
    assert_eq!(
        screenplay_body(&xml),
        [("Scene Heading", "INT. RETRY".into())]
    );
}
