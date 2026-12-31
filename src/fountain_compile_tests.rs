use super::*;
use scribbler::{
    compile::{CompilePreset, FountainMetadataRow, Replacement},
    rich_text::{AnnotationKind, FormatChange},
    scriptwriting::{Element, ScriptDocument},
};
use std::fs;

struct ExportFixture(PathBuf);

impl ExportFixture {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!("scribbler-fountain-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        Self(directory)
    }
}

impl Drop for ExportFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn workspace() -> Workspace {
    let mut workspace = Workspace::blank();
    workspace
        .compile_settings
        .switch_output(CompileFormat::Fountain);
    workspace.compile_settings.fountain.metadata.clear();
    workspace
}

fn screenplay(title: &str, source: &str) -> Item {
    let mut item = Item::new(title, Kind::Text);
    let (script, text) = ScriptDocument::from_fountain(source);
    item.script = Some(script);
    item.text = text;
    item
}

fn compile(workspace: &mut Workspace, directory: &ExportFixture, ids: &[Uuid]) -> String {
    let path = directory.0.join("script.fountain");
    workspace.compile_to(ids, &path).unwrap();
    fs::read_to_string(path).unwrap()
}

#[test]
fn fountain_t01_destination_scope_layouts_and_reopen() {
    let directory = ExportFixture::new();
    let mut workspace = workspace();
    let first = screenplay("First", ".INT. STUDIO\n@ADA\nParlé TOKEN.");
    let first_id = first.id;
    let second = screenplay("Second", ".EXT. FIELD\n@LÉO\nBonjour café.");
    let second_id = second.id;
    let mut excluded = screenplay("Excluded", ".EXT. EXCLUDED\n@SECRET\nNever seen.");
    excluded.included = false;
    let mut group = Item::new("Group", Kind::Folder);
    let group_id = group.id;
    group.children.extend([first, excluded, second]);
    let mut title = Item::new("Title document", Kind::Text);
    title.text = "A screenplay".into();
    let title_id = title.id;
    group.children.insert(0, title);
    let outside = screenplay("Outside", ".EXT. OUTSIDE\n@ELSEWHERE\nOutside scope.");
    let outside_id = outside.id;
    workspace.project.items[0].children.extend([group, outside]);
    let settings = &mut workspace.compile_settings;
    settings.scope = Some(group_id);
    settings.replacements.push(Replacement {
        find: "TOKEN".into(),
        replace: "漢字".into(),
        ..Default::default()
    });
    settings.set_item_layout(first_id, Some(SectionLayout::Text));
    settings.set_item_layout(second_id, Some(SectionLayout::TextOnNewPage));
    settings.set_item_layout(title_id, Some(SectionLayout::ScriptTitlePage));
    assert!(compile_destinations(false).any(|format| format == CompileFormat::Fountain));
    assert_eq!(
        settings.format.presets(),
        &[CompilePreset::ScriptOrScreenplay]
    );
    assert_eq!(settings.preset(), CompilePreset::ScriptOrScreenplay);
    let layouts = section_layout_choices(settings, None);
    assert_eq!(
        layouts[1..]
            .iter()
            .map(|layout| compile_section_layout_name(settings, *layout))
            .collect::<Vec<_>>(),
        ["Text Section", "New Page", "Title Page"]
    );
    let ids = workspace.default_compile_selection();
    assert_eq!(ids, [title_id, first_id, second_id]);
    for (name, selection) in [("without-title", &ids[1..]), ("with-title", &ids[..])] {
        let mut selection = selection.to_vec();
        selection.push(outside_id);
        assert!(workspace.prepare_compile_export(&selection));
        workspace.finish_compile_export(
            &selection,
            Some(directory.0.join(name)),
            |_| panic!("new destination prompted for replacement"),
            |_, _| Ok(()),
        );
        assert!(workspace.problem.is_none());
        let output = fs::read_to_string(directory.0.join(format!("{name}.fountain"))).unwrap();
        let script =
            ".INT. STUDIO\n\n@ADA\nParlé 漢字.\n\n===\n\n.EXT. FIELD\n\n@LÉO\nBonjour café.\n";
        if name == "with-title" {
            assert_eq!(output, format!("===\n\nA screenplay\n\n===\n\n{script}"));
        } else {
            assert_eq!(output, script);
        }
    }
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 2);
    let path = directory.0.join("Fountain.scribbler");
    workspace.project.write(&path).unwrap();
    let saved = Project::read(&path).unwrap().compile_settings.unwrap();
    assert_eq!(saved.format, CompileFormat::Fountain);
    assert_eq!(saved.scope, Some(group_id));
    assert_eq!(
        saved.item_layout(title_id),
        Some(SectionLayout::ScriptTitlePage)
    );
    assert_eq!(
        saved.item_layout(second_id),
        Some(SectionLayout::TextOnNewPage)
    );
}

#[test]
fn fountain_t02_independent_headers_summaries_and_binder_depth() {
    let directory = ExportFixture::new();
    let mut workspace = workspace();
    let mut scene = screenplay(
        "<$parenttitle> / <$projecttitle>",
        "!Action first\n.INT. ONE\n!Middle\n.EXT. TWO",
    );
    scene.synopsis = Some("First <$projecttitle>\nSecond <$parenttitle>".into());
    let scene_id = scene.id;
    let mut ordinary = Item::new("Ordinary", Kind::Text);
    ordinary.text = "Ordinary text.".into();
    ordinary.synopsis = Some("Ordinary summary.".into());
    let ordinary_id = ordinary.id;
    let mut folder = Item::new("West", Kind::Folder);
    let folder_id = folder.id;
    folder.children.extend([scene, ordinary]);
    workspace.project.items[0].children.push(folder);
    workspace.compile_settings.book_title = "Harbor".into();
    let ids = [scene_id, ordinary_id];
    for scope in [None, Some(folder_id)] {
        workspace.compile_settings.scope = scope;
        for (titles, summaries, depth) in [
            (true, false, false),
            (false, true, false),
            (true, true, false),
            (true, true, true),
        ] {
            let options = &mut workspace.compile_settings.fountain;
            options.include_titles = titles;
            options.include_synopses = summaries;
            options.use_binder_depth = depth;
            let output = compile(&mut workspace, &directory, &ids);
            let prefix = if depth { "##" } else { "#" };
            let scene_title = format!("{prefix} West / Harbor\n\n");
            let ordinary_title = format!("{prefix} Ordinary\n\n");
            let synopsis = "= First Harbor\n\n= Second West\n";
            let mark = if titles {
                format!(
                    "{scene_title}{}.INT. ONE\n",
                    if summaries {
                        format!("{synopsis}\n")
                    } else {
                        String::new()
                    }
                )
            } else {
                format!(".INT. ONE\n\n{synopsis}")
            };
            assert!(
                output.contains(&format!("!Action first\n\n{mark}\n!Middle")),
                "{output:?}"
            );
            assert!(output.contains("\n\n.EXT. TWO\n"));
            assert!(output.ends_with(&format!(
                ".EXT. TWO\n\n{}{}Ordinary text.\n",
                if titles { &ordinary_title } else { "" },
                if summaries {
                    "= Ordinary summary.\n\n"
                } else {
                    ""
                }
            )));
        }
    }
}

#[test]
fn fountain_t03_metadata_block_and_title_document() {
    let directory = ExportFixture::new();
    let mut workspace = workspace();
    let mut title = Item::new("Leading", Kind::Text);
    title.text = "Leading document text".into();
    let id = title.id;
    workspace.project.items[0].children.push(title);
    let settings = &mut workspace.compile_settings;
    settings.book_title = "Harbor".into();
    settings.book_author = "Élodie King".into();
    settings.fdx_first_document_title_page = true;
    settings.fountain = Default::default();
    settings.set_item_layout(id, Some(SectionLayout::ScriptTitlePage));
    assert_eq!(
        settings.fountain.metadata_block(),
        "Title: <$projecttitle>\nAuthor: <$author>\n"
    );
    let body = "===\n\nLeading document text\n\n===\n";
    assert_eq!(
        compile(&mut workspace, &directory, &[id]),
        format!("Title: Harbor\nAuthor: Élodie King\n\n{body}")
    );
    let settings = &mut workspace.compile_settings.fountain;
    settings.metadata.push(FountainMetadataRow {
        key: "Contact".into(),
        value: "  First   \n     Second  ".into(),
    });
    settings.metadata.swap(0, 2);
    let copied = settings.metadata_block();
    settings.set_metadata_block(&copied).unwrap();
    assert_eq!(settings.metadata_block(), copied);
    assert_eq!(
        compile(&mut workspace, &directory, &[id]),
        format!("Contact:\n   First\n   Second\nAuthor: Élodie King\nTitle: Harbor\n\n{body}")
    );
    let settings = &mut workspace.compile_settings.fountain;
    assert!(settings.set_metadata_block("malformed").is_err());
    assert!(settings.set_metadata_block(": empty key").is_err());
    assert_eq!(settings.metadata_block(), copied);
    settings
        .set_metadata_block("Custom: first\nCustom:\n   A\n   \n   B")
        .unwrap();
    assert_eq!(
        compile(&mut workspace, &directory, &[id]),
        format!("Custom: first\nCustom:\n   A\n   \n   B\n\n{body}")
    );
    workspace
        .compile_settings
        .fountain
        .set_metadata_block("")
        .unwrap();
    assert_eq!(compile(&mut workspace, &directory, &[id]), body);
}

#[test]
fn fountain_t04_screenplay_roles_notes_and_struck_text() {
    let directory = ExportFixture::new();
    let mut workspace = workspace();
    let mut item = screenplay(
        "Scene",
        ".INT. STUDIO\n!Run obsolete and stay.\n@ADA\n(whispering)\nVoilà inline-comment then inline-footnote.\n\n@LÉO ^\nOui.\n\n> Fade towards blue\n\n> CUT TO:",
    );
    let id = item.id;
    let rich = item.rich_text.get_or_insert_with(Default::default);
    let find = |value: &str| {
        let start = item.text.find(value).unwrap();
        start..start + value.len()
    };
    rich.apply(
        &item.text,
        find("obsolete"),
        FormatChange::Strikethrough(true),
    );
    for (kind, anchor, body) in [
        (AnnotationKind::Comment, "Run", "linked [[comment]]"),
        (AnnotationKind::Footnote, "stay", "linked footnote"),
        (AnnotationKind::InlineAnnotation, "inline-comment", ""),
        (AnnotationKind::InlineFootnote, "inline-footnote", ""),
    ] {
        rich.add_annotation(&item.text, find(anchor), kind, body)
            .unwrap();
    }
    let mut ordinary = Item::new("Ordinary", Kind::Text);
    ordinary.text = "Unstyled action.".into();
    let ordinary_id = ordinary.id;
    workspace.project.items[0].children.extend([item, ordinary]);
    for (footnotes, comments) in [(false, false), (false, true), (true, false), (true, true)] {
        for remove_struck in [false, true] {
            let options = &mut workspace.compile_settings.fountain;
            options.include_footnotes = footnotes;
            options.include_comments = comments;
            options.remove_struck_text = remove_struck;
            let output = compile(&mut workspace, &directory, &[id, ordinary_id]);
            for (markup, expected) in [
                ("[[linked [ [comment] ] ]]", comments),
                ("[[inline-comment]]", comments),
                ("[[linked footnote]]", footnotes),
                ("[[inline-footnote]]", footnotes),
                ("/* obsolete */", !remove_struck),
            ] {
                assert_eq!(output.contains(markup), expected, "{output}");
            }
            assert_eq!(output.contains("obsolete"), !remove_struck);
            assert!(
                output.ends_with(
                    "\n\n@LÉO ^\nOui.\n\n>Fade towards blue\n\nCUT TO:\n\nUnstyled action.\n"
                ),
                "{output}"
            );
            let (script, text) = ScriptDocument::from_fountain(&output);
            for (line, element) in [
                ("INT. STUDIO", Element::Scene),
                ("Run", Element::Action),
                ("ADA", Element::Character),
                ("(whispering)", Element::Parenthetical),
                ("Voilà", Element::Dialogue),
                ("CUT TO:", Element::Transition),
                ("Fade towards blue", Element::Transition),
            ] {
                let index = text
                    .lines()
                    .position(|text| text.starts_with(line))
                    .unwrap();
                assert_eq!(script.kind(index), element, "{output}");
            }
        }
    }
}

#[test]
fn fountain_t05_cancel_decline_fail_and_retry() {
    let directory = ExportFixture::new();
    let mut workspace = workspace();
    let id = workspace.selected.unwrap();
    workspace.project.get_mut(id).unwrap().text = "Saved café.".into();
    workspace.compile_selection = Some(vec![id]);
    assert!(workspace.prepare_compile_export(&[id]));
    let picked = directory.0.join("Existing");
    let destination = picked.with_extension("fountain");
    fs::write(&destination, b"sentinel").unwrap();
    workspace.finish_compile_export(
        &[id],
        None,
        |_| panic!("cancel asked for replacement"),
        |_, _| panic!("opened canceled export"),
    );
    workspace.finish_compile_export(
        &[id],
        Some(picked),
        |path| {
            assert_eq!(path, destination);
            false
        },
        |_, _| panic!("opened declined export"),
    );
    assert_eq!(workspace.compile_selection, Some(vec![id]));
    assert!(workspace.problem.is_none());
    assert_eq!(fs::read(&destination).unwrap(), b"sentinel");
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
    let blocked = directory.0.join("blocked.fountain");
    fs::create_dir(&blocked).unwrap();
    fs::write(blocked.join("keep"), b"blocked sentinel").unwrap();
    workspace.finish_compile_export(
        &[id],
        Some(blocked.clone()),
        |_| true,
        |_, _| panic!("opened failed export"),
    );
    assert!(
        workspace
            .problem
            .take()
            .unwrap()
            .contains("Could not export the document.")
    );
    assert_eq!(workspace.compile_selection, Some(vec![id]));
    assert_eq!(fs::read(blocked.join("keep")).unwrap(), b"blocked sentinel");
    assert_eq!(fs::read(&destination).unwrap(), b"sentinel");
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 2);
    let retry = directory.0.join("Retry");
    workspace.finish_compile_export(&[id], Some(retry.clone()), |_| true, |_, _| Ok(()));
    assert!(workspace.compile_selection.is_none());
    assert!(workspace.problem.is_none());
    assert_eq!(
        fs::read_to_string(retry.with_extension("fountain")).unwrap(),
        "Saved café.\n"
    );
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 3);
}
