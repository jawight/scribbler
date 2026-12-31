use super::*;
use crate::TreeAction;
use scribbler::{
    metadata::FieldValue,
    organization::ReferenceTarget,
    project::{Item, Project, Snapshot},
    rich_text::{FormatChange, ParagraphAlignment, ParagraphFormat, RichText},
};
use std::{fs, path::PathBuf};

pub(crate) fn documents(bodies: &[&str]) -> (Workspace, Uuid, Vec<Uuid>) {
    let mut workspace = Workspace::blank();
    let draft = &mut workspace.project.items[0];
    draft.children = bodies
        .iter()
        .zip('A'..)
        .map(|(&body, initial)| {
            let mut item = Item::new(initial.to_string(), Kind::Text);
            item.text = body.to_owned();
            item
        })
        .collect();
    let ids = draft.children.iter().map(|item| item.id).collect();
    let draft = draft.id;
    (workspace, draft, ids)
}

pub(crate) fn saved(workspace: &mut Workspace) -> PathBuf {
    let base = std::env::var_os("SCRIBBLER_MERGE_TEST_TMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let directory = base.join(format!("document-merge-{}", Uuid::new_v4()));
    fs::create_dir_all(&directory).unwrap();
    let path = directory.join("project.scbr");
    workspace.project.write_new_verified(&path).unwrap();
    workspace.saved = workspace.project.clone();
    workspace.path = Some(path.clone());
    path
}

pub(crate) fn run(workspace: &mut Workspace, ctx: &egui::Context, input: egui::RawInput) {
    let _ = ctx.run_ui(input, |ui| workspace.document_merge_dialog(ui.ctx()));
}

pub(crate) fn in_trash(project: &Project, item: Uuid) -> bool {
    project
        .items
        .iter()
        .find(|item| item.kind == Kind::Trash)
        .unwrap()
        .children
        .iter()
        .any(|child| child.id == item)
}

#[test]
fn dm_t01_binder_order_survivor_metadata_and_reopen() {
    let (mut workspace, draft, ids) = documents(&["first", "unrelated", "last"]);
    let [a, sibling, b] = ids.as_slice() else {
        unreachable!()
    };
    for (index, &id) in [a, b].into_iter().enumerate() {
        let item = workspace.project.get_mut(id).unwrap();
        item.label = Some(format!("Label {index}"));
        item.status = Some(format!("Status {index}"));
        item.metadata.section = Some(Uuid::new_v4());
        item.metadata
            .custom
            .insert(Uuid::new_v4(), FieldValue::Text(format!("Field {index}")));
        item.included = index == 1;
    }
    let path = saved(&mut workspace);
    let a_before = workspace.project.get(*a).unwrap().clone();
    let b_before = workspace.project.get(*b).unwrap().clone();
    let other = workspace.project.get(*sibling).unwrap().clone();
    workspace.select_binder_row(*b, egui::Modifiers::NONE, &ids);
    workspace.select_binder_row(*a, egui::Modifiers::COMMAND, &ids);
    let (order, origin) = workspace.active_merge_selection();
    assert_eq!(order, [*a, *b]);
    workspace.request_document_merge(order, origin);
    run(
        &mut workspace,
        &egui::Context::default(),
        Default::default(),
    );
    assert_eq!(workspace.problem, None);
    assert_eq!(workspace.selected, Some(*a));
    let reopened = Project::read(&path).unwrap();
    let children = &reopened.get(draft).unwrap().children;
    assert_eq!(
        children.iter().map(|item| item.id).collect::<Vec<_>>(),
        [*a, *sibling]
    );
    assert_eq!(children[0].title, a_before.title);
    assert_eq!(children[0].label, a_before.label);
    assert_eq!(children[0].status, a_before.status);
    assert_eq!(children[0].metadata, a_before.metadata);
    assert_eq!(children[0].included, a_before.included);
    assert_eq!(children[0].text, "first\n\nlast");
    assert_eq!(children[1], other);
    assert_eq!(reopened.get(*b), Some(&b_before));
    assert!(in_trash(&reopened, *b));
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn dm_t02_promote_children_of_selected_folder_and_text() {
    let (mut workspace, draft, ids) = documents(&["first", "unrelated", "last"]);
    let mut expected = Vec::new();
    let mut preserved = Vec::new();
    for (index, &id) in ids.iter().enumerate() {
        if index != 2 {
            expected.push(id);
        }
        if index == 1 {
            continue;
        }
        let item = workspace.project.get_mut(id).unwrap();
        if index == 0 {
            item.kind = Kind::Folder;
        }
        for ordinal in 0..2 {
            let mut child = Item::new(format!("Child {index}-{ordinal}"), Kind::Text);
            child.text = child.title.clone();
            if index == 0 && ordinal == 0 {
                let mut grandchild = Item::new("Grandchild", Kind::Text);
                grandchild.text = "Independent grandchild".into();
                child.children.push(grandchild);
            }
            expected.push(child.id);
            preserved.push(child.clone());
            item.children.push(child);
        }
    }
    workspace.request_document_merge(vec![ids[0], ids[2]], MergeOrigin::Binder);
    run(
        &mut workspace,
        &egui::Context::default(),
        Default::default(),
    );
    let children = &workspace.project.get(draft).unwrap().children;
    assert_eq!(
        children.iter().map(|item| item.id).collect::<Vec<_>>(),
        expected
    );
    for child in preserved {
        assert_eq!(workspace.project.get(child.id), Some(&child));
    }
    assert_eq!(children[0].text, "first\n\nlast");
    assert!(children[0].children.is_empty());
    assert!(in_trash(&workspace.project, ids[2]));
}

#[test]
fn dm_t03_separators_rich_content_notes_keywords_bookmarks_and_snapshots() {
    for (separator, expected) in [
        (Separator::SingleReturn, "\n"),
        (Separator::EmptyLine, "\n\n"),
        (Separator::Custom, "\n***\n"),
    ] {
        let (mut workspace, _, ids) = documents(&["first  ", "", "é Last"]);
        for (index, &id) in ids.iter().enumerate() {
            let item = workspace.project.get_mut(id).unwrap();
            item.notes = Some(format!("note {index}"));
            item.synopsis = Some(format!("synopsis {index}"));
            let mut snapshot =
                Snapshot::new(format!("Version {index}"), format!("snapshot {index}"));
            snapshot.captured_at_unix = Some(if index == 1 { 20 } else { 10 });
            item.text_snapshots.push(snapshot);
        }
        let last = workspace.project.get_mut(ids[2]).unwrap();
        let mut rich = RichText::default();
        let ink = 0.."é".len();
        assert!(rich.apply(&last.text, ink, FormatChange::Bold(true)));
        rich.apply_paragraph_style(
            0,
            ParagraphFormat {
                alignment: ParagraphAlignment::Right,
                ..Default::default()
            },
        );
        rich.insert_table_at(&last.text, 0, 2, 2).unwrap();
        last.rich_text = Some(rich);
        let last_before = last.clone();

        let org = workspace
            .project
            .organization_state
            .get_or_insert_with(Default::default);
        let common = org.create_keyword("Common");
        let extra = org.create_keyword("Extra");
        org.assign_keyword(ids[0], common).unwrap();
        org.assign_keyword(ids[2], common).unwrap();
        org.assign_keyword(ids[2], extra).unwrap();
        let web = ReferenceTarget::External("https://example.org".into());
        org.add_bookmark(Some(ids[0]), "Web", web.clone()).unwrap();
        org.add_bookmark(Some(ids[2]), "Duplicate", web.clone())
            .unwrap();
        org.add_bookmark(Some(ids[2]), "Survivor", ReferenceTarget::Item(ids[0]))
            .unwrap();
        org.add_bookmark(Some(ids[0]), "Consumed", ReferenceTarget::Item(ids[2]))
            .unwrap();
        org.add_bookmark(
            Some(ids[1]),
            "Second web",
            ReferenceTarget::External("https://example.com".into()),
        )
        .unwrap();

        workspace.document_merge.separator = separator;
        workspace.document_merge.custom_separator = "***".into();
        workspace.request_document_merge(ids.clone(), MergeOrigin::Binder);
        run(
            &mut workspace,
            &egui::Context::default(),
            Default::default(),
        );
        let merged = workspace.project.get(ids[0]).unwrap();
        assert_eq!(merged.text, format!("first  {expected}é Last"));
        let rich = merged.rich_text.as_ref().unwrap();
        let offset = "first  ".len() + expected.len();
        assert_eq!(rich.spans()[0].range, offset..offset + "é".len());
        assert!(rich.format_at(offset).bold);
        assert!(!rich.format_at(offset - 1).bold);
        assert_eq!(
            rich.paragraph_style_at(offset).unwrap().alignment,
            ParagraphAlignment::Right
        );
        assert_eq!(rich.tables()[0].anchor(), Some(offset));
        assert_eq!(merged.notes.as_deref(), Some("note 0\n\nnote 1\n\nnote 2"));
        assert_eq!(
            merged.synopsis.as_deref(),
            Some("synopsis 0\nsynopsis 1\nsynopsis 2")
        );
        assert_eq!(merged.text_snapshots.len(), 2);
        assert_eq!(
            merged.text_snapshots[0].text,
            format!("snapshot 0{expected}snapshot 2")
        );
        assert_eq!(merged.text_snapshots[1].text, "snapshot 1");
        assert_eq!(workspace.project.get(ids[2]), Some(&last_before));
        let org = workspace.project.organization_state.as_ref().unwrap();
        assert_eq!(org.item_keywords(ids[0]).count(), 2);
        assert_eq!(org.bookmarks_for(Some(ids[0])).count(), 2);
        assert!(
            org.bookmarks_for(Some(ids[0]))
                .any(|bookmark| bookmark.target == web)
        );
        assert_eq!(org.bookmarks_for(Some(ids[2])).count(), 2);
    }
}

#[test]
fn dm_t04_eligibility_warning_cancel_accept_and_undo() {
    for count in [2, 5, 6] {
        let (mut workspace, draft, ids) = documents(&vec!["body"; count]);
        let mut media = Item::new("Research file", Kind::Text);
        media.external_media = Some("research.pdf".into());
        let media = workspace
            .project
            .add_relative(media, Some(workspace.project.items[1].id))
            .unwrap();
        let ctx = egui::Context::default();
        workspace.apply_tree_action(TreeAction::Move(ids[1], -1));
        assert!(workspace.can_replay_binder_history(false));
        let before = workspace.project.clone();
        for invalid in [vec![ids[0]], vec![ids[0], media]] {
            workspace.request_document_merge(invalid, MergeOrigin::Binder);
            assert!(workspace.document_merge.pending.is_none());
            assert_eq!(workspace.project, before);
        }
        workspace.request_document_merge(ids.clone(), MergeOrigin::Binder);
        let modal = workspace.document_merge.pending.as_ref().unwrap().confirm;
        assert_eq!(modal, count == 6);
        if modal {
            run(&mut workspace, &ctx, Default::default());
            run(
                &mut workspace,
                &ctx,
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
            );
            assert!(workspace.document_merge.pending.is_none());
            assert_eq!(workspace.project, before);
            assert!(workspace.can_replay_binder_history(false));
            workspace.request_document_merge(ids.clone(), MergeOrigin::Binder);
            run(&mut workspace, &ctx, Default::default());
            run(
                &mut workspace,
                &ctx,
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key: egui::Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    }],
                    ..Default::default()
                },
            );
            assert!(workspace.document_merge.pending.is_none());
        } else {
            run(&mut workspace, &ctx, Default::default());
        }
        assert_eq!(workspace.project.get(draft).unwrap().children.len(), 1);
        assert_eq!(
            workspace.project.get(ids[0]).unwrap().text,
            vec!["body"; count].join("\n\n")
        );
        assert!(ids[1..].iter().all(|&id| in_trash(&workspace.project, id)));
        assert!(!workspace.can_replay_binder_history(false));
        assert!(!workspace.can_replay_binder_history(true));
    }
    let (mut workspace, _, ids) = documents(&["body"; 6]);
    workspace.preferences.suppress_document_merge_warning = true;
    workspace.request_document_merge(ids, MergeOrigin::Binder);
    assert!(!workspace.document_merge.pending.as_ref().unwrap().confirm);
}

#[test]
fn dm_t05_failed_publication_is_atomic_and_retry_survives_reopen() {
    let (mut workspace, draft, ids) = documents(&["survivor", "recovered"]);
    let first = workspace.project.get_mut(ids[0]).unwrap();
    first.notes = Some("survivor notes".into());
    let source = workspace.project.get_mut(ids[1]).unwrap();
    source.notes = Some("source notes".into());
    source
        .children
        .push(Item::new("Promoted child", Kind::Text));
    let child = source.children[0].id;
    let path = saved(&mut workspace);
    let prior = workspace.project.clone();
    let backup = path.with_extension("original");
    fs::rename(&path, &backup).unwrap();
    fs::create_dir(&path).unwrap();
    let ctx = egui::Context::default();
    workspace.request_document_merge(ids.clone(), MergeOrigin::Binder);
    run(&mut workspace, &ctx, Default::default());
    assert!(
        workspace
            .problem
            .as_ref()
            .unwrap()
            .contains("Could not merge documents")
    );
    assert_eq!(workspace.project, prior);
    assert_eq!(workspace.saved, prior);
    assert_eq!(Project::read(&backup).unwrap(), prior);
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 2);
    fs::remove_dir(&path).unwrap();
    fs::rename(&backup, &path).unwrap();
    workspace.problem = None;
    workspace.request_document_merge(ids.clone(), MergeOrigin::Binder);
    run(&mut workspace, &ctx, Default::default());
    assert_eq!(workspace.problem, None);
    let reopened = Project::read(&path).unwrap();
    assert_eq!(reopened.get(draft).unwrap().children[1].id, child);
    assert_eq!(reopened.get(ids[0]).unwrap().text, "survivor\n\nrecovered");
    assert_eq!(reopened.get(ids[1]).unwrap().text, "recovered");
    assert!(in_trash(&reopened, ids[1]));
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}
