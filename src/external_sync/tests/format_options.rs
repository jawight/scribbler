use super::*;
use crate::{project::Kind, scriptwriting::Element};

fn configured(fixture: &Fixture, draft: SyncFormat, other: SyncFormat) -> ExternalSync {
    let mut sync = fixture.sync(draft);
    sync.config.scope = SyncScope::All;
    sync.config.other_format = Some(other);
    fs::create_dir(&sync.config.destination).unwrap();
    for location in [SyncLocation::Writing, SyncLocation::Research] {
        fs::create_dir(
            sync.config
                .destination
                .join(sync.layout.directory(location)),
        )
        .unwrap();
    }
    sync
}

fn project_with_docs(
    draft: &str,
    research: &str,
    draft_script: bool,
    other_script: bool,
) -> (Project, [SyncDocument; 2]) {
    let mut project = Project::new("Formats");
    let docs = std::array::from_fn(|index| {
        let (kind, location, text, script) = if index == 0 {
            (Kind::Draft, SyncLocation::Writing, draft, draft_script)
        } else {
            (
                Kind::Research,
                SyncLocation::Research,
                research,
                other_script,
            )
        };
        let title = if index == 0 {
            "Draft item"
        } else {
            "Research item"
        };
        let mut item = Item::new(title, Kind::Text);
        item.text = text.into();
        if script {
            item.script = Some(ScriptDocument::from_elements(vec![
                Element::Scene,
                Element::Character,
                Element::Dialogue,
            ]));
        }
        let id = item.id;
        let root = project
            .items
            .iter()
            .find(|item| item.kind == kind)
            .unwrap()
            .id;
        assert!(project.insert(item, root, None));
        SyncDocument {
            id,
            title: title.into(),
            text: text.into(),
            location,
        }
    });
    (project, docs)
}

fn active(sync: &ExternalSync, id: Uuid) -> PathBuf {
    sync.config
        .destination
        .join(sync.associations[&id].external_path.as_ref().unwrap())
}

fn updates(report: SyncReport) -> Vec<SyncUpdate> {
    let SyncReport::Completed(updates) = report else {
        panic!("{report:?}")
    };
    updates
}

#[test]
fn esfo_t01_defaults_independent_preferences_and_persistence() {
    assert_eq!(
        SyncFormat::ALL.map(SyncFormat::label),
        [
            "Plain Text",
            "Rich Text (RTF)",
            "Final Draft (FDX)",
            "Fountain"
        ]
    );
    let mut fresh = SyncConfig::default();
    assert!(fresh.draft_enabled);
    assert_eq!(fresh.scope, SyncScope::Writing);
    assert_eq!(fresh.other_destination, None);
    for location in [SyncLocation::Writing, SyncLocation::Research] {
        assert_eq!(fresh.format_for(location), SyncFormat::RichText);
        assert_eq!(fresh.custom_for(location), "txt");
    }
    fresh.format = SyncFormat::Fountain;
    assert_eq!(fresh.extension_for(SyncLocation::Writing), "txt");

    let fixture = Fixture::new();
    let mut sync = configured(&fixture, SyncFormat::Fountain, SyncFormat::RichText);
    sync.config.draft_extension = "fountain".into();
    let (project, docs) = project_with_docs("INT. STUDY\nJO\nHello.", "Reference.", true, false);
    sync.run_for_project(&docs, None, Some(&project)).unwrap();
    let draft = active(&sync, docs[0].id);
    assert_eq!(draft.extension().unwrap(), "fountain");
    assert!(fs::read_to_string(draft).unwrap().contains("@JO\nHello."));
    let notes = active(&sync, docs[1].id);
    assert_eq!(notes.extension().unwrap(), "rtf");
    assert!(fs::read(notes).unwrap().starts_with(br"{\rtf"));
    let reopened: ExternalSync =
        serde_json::from_slice(&serde_json::to_vec(&sync).unwrap()).unwrap();
    assert_eq!(reopened, sync);

    let old = serde_json::json!({
        "destination": "/tmp/legacy", "scope": "All", "format": "PlainText",
        "numbered": true, "automatic": false, "snapshots": true
    });
    let legacy: SyncConfig = serde_json::from_value(old).unwrap();
    assert_eq!(
        legacy.format_for(SyncLocation::Research),
        SyncFormat::PlainText
    );
}

#[test]
fn esfo_t02_rtf_and_final_draft_round_trip_under_existing_ids() {
    let fixture = Fixture::new();
    let mut sync = configured(&fixture, SyncFormat::RichText, SyncFormat::FinalDraft);
    let (mut project, docs) =
        project_with_docs("Styled prose", "INT. STUDY\nJO\nHello.", false, true);
    let (_, rich) =
        crate::interchange::decode_sync_rtf(br"{\rtf1\ansi {\b Styled prose}}", None, false)
            .unwrap();
    project.get_mut(docs[0].id).unwrap().rich_text = rich;
    sync.run_for_project(&docs, None, Some(&project)).unwrap();
    let draft = active(&sync, docs[0].id);
    let notes = active(&sync, docs[1].id);
    let (_, rich) = SyncFormat::RichText.read(&draft, None, false).unwrap();
    assert!(rich.unwrap().format_at(0).bold);
    let xml = fs::read_to_string(&notes).unwrap();
    assert!(xml.contains(r#"Type="Scene Heading""#));
    assert!(xml.contains(r#"Type="Character""#));
    assert!(xml.contains(r#"Type="Dialogue""#));
    fs::write(draft, br"{\rtf1\ansi {\i Revised prose}}").unwrap();
    fs::write(notes, xml.replace("Hello.", "Goodbye.")).unwrap();
    let imported = updates(sync.run_for_project(&docs, None, Some(&project)).unwrap());
    assert_eq!(imported.len(), 2);
    assert_eq!(imported[0].id, docs[0].id);
    assert!(imported[0].rich_text.as_ref().unwrap().format_at(0).italic);
    assert_eq!(imported[1].id, docs[1].id);
    assert!(!imported[1].is_new);
    assert!(imported[1].text.contains("Goodbye."));
    assert_eq!(
        imported[1].script.as_ref().unwrap().kind(2),
        Element::Dialogue
    );
}

#[test]
fn esfo_t03_plain_text_unicode_custom_extensions_and_blank_lines() {
    for blank_lines in [false, true] {
        let fixture = Fixture::new();
        let mut sync = configured(&fixture, SyncFormat::PlainText, SyncFormat::PlainText);
        sync.config.draft_extension = "prose".into();
        sync.config.other_extension = "notes".into();
        sync.plain_text_blank_lines = blank_lines;
        let (_, docs) = project_with_docs("Été\n\n東京", "Αθήνα\n\n🌳", false, false);
        sync.run(&docs, None).unwrap();
        assert!(!sync.has_external_changes().unwrap());
        for (doc, suffix) in docs.iter().zip(["prose", "notes"]) {
            let path = active(&sync, doc.id);
            assert_eq!(path.extension().unwrap(), suffix);
            let exported = fs::read_to_string(&path).unwrap();
            let expected = if blank_lines {
                doc.text.replace('\n', "\n\n")
            } else {
                doc.text.clone()
            };
            assert_eq!(exported, expected);
            fs::write(path, exported + " updated").unwrap();
        }
        for (updated, original) in updates(sync.run(&docs, None).unwrap()).iter().zip(&docs) {
            assert_eq!(updated.text, original.text.clone() + " updated");
        }
    }

    let fixture = Fixture::new();
    let mut sync = configured(&fixture, SyncFormat::PlainText, SyncFormat::RichText);
    sync.config.draft_extension.clear();
    let doc = document("Clear extension", "Text");
    sync.run(std::slice::from_ref(&doc), None).unwrap();
    assert_eq!(active(&sync, doc.id).extension().unwrap(), "txt");
}

#[test]
fn esfo_t04_case_insensitive_fixed_parsers_with_mixed_scopes() {
    let fixture = Fixture::new();
    let mut sync = configured(&fixture, SyncFormat::PlainText, SyncFormat::FinalDraft);
    let draft = sync
        .config
        .destination
        .join(sync.layout.directory(SyncLocation::Writing));
    let notes = sync
        .config
        .destination
        .join(sync.layout.directory(SyncLocation::Research));
    let fdx = crate::compile::final_draft::encode_sync_fdx(
        "INT. FDX",
        None,
        Some(&ScriptDocument::from_elements(vec![Element::Scene])),
    );
    fs::write(draft.join("Fdx.FDX"), fdx).unwrap();
    fs::write(notes.join("Rich.RTF"), br"{\rtf1\ansi {\b Styled}}").unwrap();
    fs::write(draft.join("Fountain.FOUNTAIN"), "@ANA\nDialogue").unwrap();
    fs::write(
        notes.join("Screenplay.SPMD"),
        ".A FORCED SCENE\n@PAT\nHello",
    )
    .unwrap();
    let imported = updates(sync.run(&[], None).unwrap());
    assert_eq!(imported.len(), 4);
    let find = |title| {
        imported
            .iter()
            .find(|update| update.title == title)
            .unwrap()
    };
    assert_eq!(find("Fdx").text, "INT. FDX");
    assert!(find("Fdx").script.is_none());
    assert_eq!(find("Fountain").text, "ANA\nDialogue");
    assert!(find("Fountain").script.is_none());
    assert!(find("Rich").rich_text.as_ref().unwrap().format_at(0).bold);
    assert!(find("Rich").script.is_some());
    assert_eq!(
        find("Screenplay").script.as_ref().unwrap().kind(0),
        Element::Scene
    );
}

#[test]
fn esfo_t05_ambiguous_fountain_and_empty_extension() {
    let fixture = Fixture::new();
    let mut sync = configured(&fixture, SyncFormat::Fountain, SyncFormat::Fountain);
    let (project, docs) = project_with_docs(
        "Ordinary prose.\n@Literal.",
        "INT. STUDY\nJO\nHello.",
        false,
        true,
    );
    sync.run_for_project(&docs, None, Some(&project)).unwrap();
    let ordinary = active(&sync, docs[0].id);
    let scripted = active(&sync, docs[1].id);
    assert_eq!(fs::read_to_string(&ordinary).unwrap(), docs[0].text);
    assert!(fs::read_to_string(&scripted).unwrap().contains("@JO"));
    fs::write(
        ordinary.parent().unwrap().join("New draft.txt"),
        "@MIA\nNew draft",
    )
    .unwrap();
    fs::write(
        scripted.parent().unwrap().join("New note.txt"),
        "@MIA\nNew note",
    )
    .unwrap();
    fs::write(&ordinary, "@Literal prose").unwrap();
    fs::write(&scripted, "@MIA\nRevised").unwrap();
    let imported = updates(sync.run_for_project(&docs, None, Some(&project)).unwrap());
    assert_eq!(imported.len(), 4);
    assert_eq!(imported[0].text, "@Literal prose");
    assert!(imported[0].script.is_none());
    assert_eq!(imported[1].text, "MIA\nRevised");
    assert_eq!(
        imported[1].script.as_ref().unwrap().kind(0),
        Element::Character
    );
    for update in &imported[2..] {
        assert!(update.is_new);
        assert!(update.text.starts_with("MIA\n"));
        assert_eq!(update.script.as_ref().unwrap().kind(0), Element::Character);
    }

    let fixture = Fixture::new();
    let mut sync = configured(&fixture, SyncFormat::Fountain, SyncFormat::RichText);
    sync.config.draft_extension.clear();
    let (project, docs) = project_with_docs("INT. STUDY\nJO\nHello.", "Reference", true, false);
    sync.run_for_project(&docs, None, Some(&project)).unwrap();
    assert_eq!(active(&sync, docs[0].id).extension().unwrap(), "fountain");
}

#[test]
fn esfo_t06_malformed_fdx_and_unsafe_suffix_do_not_write() {
    let fixture = Fixture::new();
    let mut sync = configured(&fixture, SyncFormat::RichText, SyncFormat::FinalDraft);
    let (project, mut docs) = project_with_docs("Draft", "INT. STUDY\nJO\nHello.", false, true);
    sync.run_for_project(&docs, None, Some(&project)).unwrap();
    let first = active(&sync, docs[0].id);
    let other = active(&sync, docs[1].id);
    let first_bytes = fs::read(&first).unwrap();
    fs::write(&other, b"<FinalDraft><Content>").unwrap();
    docs[0].text = "Would export".into();
    assert!(matches!(
        sync.run_for_project(&docs, None, Some(&project)),
        Err(SyncError::Read(path, _)) if path == other
    ));
    assert_eq!(fs::read(first).unwrap(), first_bytes);
    assert_eq!(project.get(docs[1].id).unwrap().text, docs[1].text);
    assert_eq!(fs::read(&other).unwrap(), b"<FinalDraft><Content>");

    sync.config.format = SyncFormat::PlainText;
    for unsafe_extension in ["../../escape", r"..\escape", "/absolute", "."] {
        sync.config.draft_extension = unsafe_extension.into();
        assert!(
            matches!(sync.run(&docs, None), Err(SyncError::Io(err)) if err.kind() == io::ErrorKind::InvalidInput)
        );
    }
    assert!(!fixture.0.join("escape").exists());
}

#[test]
fn esfo_t07_scope_format_migration_archives_previous_associated_copy() {
    let fixture = Fixture::new();
    let mut sync = configured(&fixture, SyncFormat::PlainText, SyncFormat::RichText);
    sync.config.draft_extension = "old".into();
    let (_, docs) = project_with_docs("Prose", "Research", false, false);
    sync.run(&docs, None).unwrap();
    let previous = active(&sync, docs[0].id);
    let other = active(&sync, docs[1].id);
    let original_bytes = fs::read(&other).unwrap();
    let number = sync.associations[&docs[0].id].number;
    sync.config.format = SyncFormat::RichText;
    assert!(updates(sync.run(&docs, None).unwrap()).is_empty());
    let draft = active(&sync, docs[0].id);
    assert_eq!(draft.extension().unwrap(), "rtf");
    assert_eq!(sync.associations[&docs[0].id].number, number);
    assert!(!previous.exists());
    let archived = sync
        .config
        .destination
        .join(sync.archive_directory_name())
        .join(previous.file_name().unwrap());
    assert_eq!(fs::read_to_string(archived).unwrap(), "Prose");
    assert_eq!(active(&sync, docs[1].id), other);
    assert_eq!(fs::read(other).unwrap(), original_bytes);
    assert!(!sync.has_external_changes().unwrap());
}
