use super::*;
use crate::TreeAction;
use scribbler::{
    group_views::CardPosition,
    project::{Attachment, Item, Kind, Project},
    rich_text::{AnnotationKind, CharacterFormat, RichText, StyleKind},
};
use std::{fs, path::PathBuf};

pub(crate) fn fixture(titles: &[&str]) -> (Workspace, Uuid, Vec<Uuid>) {
    let mut workspace = Workspace::blank();
    let root = &mut workspace.project.items[0];
    root.children = titles
        .iter()
        .map(|title| Item::new(*title, Kind::Text))
        .collect();
    let ids = root.children.iter().map(|item| item.id).collect();
    let draft = root.id;
    (workspace, draft, ids)
}

pub(crate) fn titles(project: &Project, parent: Uuid) -> Vec<&str> {
    project
        .get(parent)
        .unwrap()
        .children
        .iter()
        .map(|item| item.title.as_str())
        .collect()
}

pub(crate) fn add_prior_edit(workspace: &mut Workspace) {
    let first = Item::new("Original", Kind::Text);
    let second = Item::new("Moved", Kind::Text);
    let moved = second.id;
    workspace.project.items[1].children.extend([first, second]);
    workspace.apply_tree_action(TreeAction::Move(moved, -1));
    assert!(workspace.can_replay_binder_history(false));
}

fn reopened(project: &Project) -> Project {
    let dir = std::env::var_os("SCRIBBLER_DUPLICATE_TEST_TMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let path = dir.join(format!("duplicate-{}.scbr", Uuid::new_v4()));
    project.write_new_verified(&path).unwrap();
    let reopened = Project::read(&path).unwrap();
    fs::remove_file(path).unwrap();
    reopened
}

#[test]
fn ddm_t01_binder_order_selection_and_undo() {
    for full in [false, true] {
        let (mut workspace, draft, ids) = fixture(&["A", "Keep", "B", "C"]);
        add_prior_edit(&mut workspace);
        workspace.select_binder_row(ids[2], egui::Modifiers::NONE, &ids);
        workspace.select_binder_row(ids[0], egui::Modifiers::COMMAND, &ids);
        assert_eq!(workspace.binder_selection, [ids[2], ids[0]]);
        workspace.apply_tree_action(TreeAction::Duplicate(ids[0], full));
        let copies = if full { ["A-1", "B-1"] } else { ["A", "B"] };
        assert_eq!(
            titles(&workspace.project, draft),
            ["A", "Keep", "B", copies[0], copies[1], "C"]
        );
        let rows = &workspace.project.get(draft).unwrap().children;
        assert_eq!(workspace.binder_selection, [rows[3].id, rows[4].id]);
        assert_eq!(workspace.selected, Some(rows[3].id));
        assert_eq!(
            workspace.tree_reveal.as_ref().unwrap().0.last(),
            Some(&rows[3].id)
        );
        assert!(!workspace.can_replay_binder_history(false));
        assert!(!workspace.can_replay_binder_history(true));
    }
}

#[test]
fn ddm_t02_cross_parent_and_selected_descendant_anchor_after_reopen() {
    for full in [false, true] {
        let (mut workspace, draft, ids) = fixture(&["A"]);
        let mut group = Item::new("Group", Kind::Folder);
        let group_id = group.id;
        let scene = Item::new("Scene", Kind::Text);
        let scene_id = scene.id;
        group
            .children
            .extend([scene, Item::new("Keep", Kind::Text)]);
        workspace
            .project
            .get_mut(draft)
            .unwrap()
            .children
            .push(group);
        for nested in [false, true] {
            let mut project = workspace.project.clone();
            let selected = [if nested { group_id } else { ids[0] }, scene_id];
            let copies = project.duplicate_items(&selected, full);
            let project = reopened(&project);
            assert_eq!(titles(&project, draft), ["A", "Group"]);
            let children = &project.get(group_id).unwrap().children;
            assert_eq!(children[0].id, scene_id);
            assert_eq!(children.last().unwrap().title, "Keep");
            assert_eq!(
                children[1..children.len() - 1]
                    .iter()
                    .map(|item| item.id)
                    .collect::<Vec<_>>(),
                copies
            );
            if nested && full {
                assert_eq!(titles(&project, group_id), ["Scene", "Group", "Keep"]);
                assert_eq!(titles(&project, copies[0]), ["Scene", "Keep"]);
            } else {
                assert_eq!(copies.len(), 2);
                assert_eq!(children[1].title, if nested { "Group" } else { "A" });
                assert_eq!(children[2].title, if full { "Scene-1" } else { "Scene" });
                assert!(children[1].children.is_empty());
                assert!(children[2].children.is_empty());
            }
        }
    }
}

#[test]
fn ddm_t03_title_collisions_padding_and_untitled_items() {
    let (mut workspace, draft, mut ids) = fixture(&["Scene-009", "", "Available"]);
    let mut group = Item::new("Folder", Kind::Folder);
    group.children.push(Item::new("Scene-009", Kind::Text));
    ids.push(group.id);
    workspace
        .project
        .get_mut(draft)
        .unwrap()
        .children
        .push(group);
    let mut target = Item::new("Target", Kind::Folder);
    target.children = ["Scene-009", "SCENE-010", "", "Anchor"]
        .map(|title| Item::new(title, Kind::Text))
        .into();
    ids.push(target.children[3].id);
    workspace
        .project
        .get_mut(draft)
        .unwrap()
        .children
        .push(target);
    for full in [false, true] {
        let mut project = workspace.project.clone();
        let copies = project.duplicate_items(&ids, full);
        let result = copies
            .iter()
            .map(|id| project.get(*id).unwrap().title.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            result,
            if full {
                ["Scene-011", "", "Available", "Folder", "Anchor-1"]
            } else {
                ["Scene-009", "", "Available", "Folder", "Anchor"]
            }
        );
        if full {
            assert_eq!(titles(&project, copies[3]), ["Scene-009"]);
        }
    }
}

#[test]
fn ddm_t04_empty_selection_text_focus_mixed_sources_and_trash() {
    let (mut workspace, draft, ids) = fixture(&["A"]);
    workspace.selected = None;
    assert!(workspace.binder_duplicate_selection(None).is_empty());
    let initial = workspace.project.clone();
    for full in [false, true] {
        assert!(!workspace.project.can_duplicate_items(&[]));
        workspace.request_document_duplication(Vec::new(), full, Origin::Binder);
        assert_eq!(workspace.project, initial);
    }
    let ctx = egui::Context::default();
    let editor = egui::Id::new("test editor focus");
    let mut text = String::new();
    let mut make_frame = |input| {
        let _ = ctx.run_ui(input, |ui| {
            let response = ui.add(egui::TextEdit::singleline(&mut text).id(editor));
            response.request_focus();
            let mut action = None;
            let mut chose = None;
            crate::item_button(
                ui,
                workspace.project.get(ids[0]).unwrap(),
                Some(ids[0]),
                &mut chose,
                &mut action,
                false,
                Default::default(),
                true,
                false,
                false,
            );
            assert!(action.is_none());
        });
    };
    make_frame(Default::default());
    make_frame(egui::RawInput {
        modifiers: egui::Modifiers::COMMAND,
        events: vec![key(egui::Key::D, egui::Modifiers::COMMAND)],
        ..Default::default()
    });
    assert_eq!(workspace.project, initial);
    let mut media = Item::new("Managed PDF", Kind::Text);
    media.attachments.push(Attachment {
        name: "sample.pdf".into(),
        data_base64: "JVBERi0xLjQK".into(),
    });
    let media_id = media.id;
    let research = workspace.project.items[1].id;
    workspace
        .project
        .get_mut(research)
        .unwrap()
        .children
        .push(media);
    for full in [false, true] {
        let mut project = workspace.project.clone();
        assert!(project.can_duplicate_items(&[ids[0], media_id]));
        let copies = project.duplicate_items(&[ids[0], media_id], full);
        assert_eq!(copies.len(), 2);
        assert_eq!(
            project.get(copies[1]).unwrap().attachments,
            project.get(media_id).unwrap().attachments
        );
    }
    let trash = workspace
        .project
        .items
        .iter_mut()
        .find(|item| item.kind == Kind::Trash)
        .unwrap();
    let item = Item::new("Trashed", Kind::Text);
    let trashed = item.id;
    let trash = {
        trash.children.push(item);
        trash.id
    };
    let initial = workspace.project.clone();
    for full in [false, true] {
        for selection in [vec![trash], vec![ids[0], trashed]] {
            assert!(!workspace.project.can_duplicate_items(&selection));
            workspace.request_document_duplication(selection, full, Origin::Binder);
            assert_eq!(workspace.project, initial);
        }
    }
    assert_eq!(titles(&workspace.project, draft), ["A"]);
}

#[test]
fn ddm_t05_payloads_snapshots_positions_and_independent_edits() {
    let (mut workspace, draft, ids) = fixture(&["Styled"]);
    let style = workspace.project.formatting.save_style(
        "Emphasis",
        StyleKind::Character,
        CharacterFormat {
            bold: true,
            ..Default::default()
        },
    );
    let mut rich = RichText::default();
    rich.add_annotation("Body", 0..4, AnnotationKind::Comment, "Comment")
        .unwrap();
    workspace
        .project
        .formatting
        .apply_style(style, &mut rich, "Body", 0..4);
    let source = workspace.project.get_mut(ids[0]).unwrap();
    source.text = "Body".to_owned();
    source.rich_text = Some(rich);
    source.notes = Some("Notes".to_owned());
    source.synopsis = Some("Synopsis".to_owned());
    source.card_image = Some(Attachment {
        name: "card.png".into(),
        data_base64: "Y2FyZA==".into(),
    });
    source.show_card_image = true;
    source.text_snapshots.push(source.snapshot("Named"));
    let mut group = Item::new("Group", Kind::Folder);
    group.children = ["First", "Second"]
        .map(|title| Item::new(title, Kind::Text))
        .into();
    let positions = [CardPosition::new(128, 64), CardPosition::new(256, 168)];
    for (child, position) in group.children.iter().zip(positions) {
        workspace
            .project
            .group_views
            .move_card(group.id, child.id, position);
    }
    let group_id = group.id;
    workspace
        .project
        .get_mut(draft)
        .unwrap()
        .children
        .push(group);
    let copies = workspace.project.duplicate_items(&[ids[0], group_id], true);
    let copy = workspace.project.get(copies[0]).unwrap();
    let original = workspace.project.get(ids[0]).unwrap();
    assert_ne!(copy.id, original.id);
    assert_eq!(copy.rich_text, original.rich_text);
    assert_eq!(copy.notes, original.notes);
    assert_eq!(copy.synopsis, original.synopsis);
    assert_eq!(copy.card_image, original.card_image);
    assert_eq!(copy.text_snapshots, original.text_snapshots);
    workspace.project.get_mut(copies[0]).unwrap().notes = Some("Edited copy".to_owned());
    let project = reopened(&workspace.project);
    let copy = project.get(copies[0]).unwrap();
    let original = project.get(ids[0]).unwrap();
    assert_eq!(copy.notes.as_deref(), Some("Edited copy"));
    assert_eq!(original.notes.as_deref(), Some("Notes"));
    assert_eq!(copy.rich_text, original.rich_text);
    assert_eq!(copy.text_snapshots, original.text_snapshots);
    assert_eq!(copy.card_image, original.card_image);
    for (index, position) in positions.into_iter().enumerate() {
        let from = &project.get(group_id).unwrap().children[index];
        let to = &project.get(copies[1]).unwrap().children[index];
        assert_ne!(from.id, to.id);
        assert_eq!(
            project.group_views.position(copies[1], to.id, index),
            position
        );
    }
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

#[test]
fn ddm_t06_progress_threshold_safe_cancel_and_inaccessible_payload() {
    for full in [false, true] {
        for count in [10, 11] {
            let (mut workspace, draft, mut ids) =
                fixture(&vec!["Document"; if full { 2 } else { count }]);
            if full {
                let group = workspace.project.get_mut(ids[0]).unwrap();
                group.kind = Kind::Folder;
                group.children = (0..count - 2)
                    .map(|_| Item::new("Child", Kind::Text))
                    .collect();
                let child = group.children.last().unwrap().id;
                ids.insert(1, child);
            }
            let original = workspace.project.clone();
            let ctx = egui::Context::default();
            workspace.request_document_duplication(ids.clone(), full, Origin::Binder);
            if count == 10 {
                assert!(workspace.document_duplicate.is_none());
                assert_eq!(
                    titles(&workspace.project, draft).len(),
                    if full { 4 } else { 20 }
                );
                continue;
            }
            let pending = workspace.document_duplicate.as_mut().unwrap();
            assert_eq!(pending.plan.total(), 11);
            pending.ready_at = Instant::now();
            let _ = ctx.run_ui(Default::default(), |ui| {
                workspace.document_duplicate_dialog(ui.ctx())
            });
            assert!(workspace.document_duplicate.as_ref().unwrap().plan.copied() > 0);
            let _ = ctx.run_ui(
                egui::RawInput {
                    events: vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
                    ..Default::default()
                },
                |ui| workspace.document_duplicate_dialog(ui.ctx()),
            );
            assert!(workspace.document_duplicate.is_none());
            assert_eq!(workspace.status, "Duplication canceled.");
            assert_eq!(workspace.project, original);
            assert_eq!(reopened(&workspace.project), original);
            workspace.request_document_duplication(ids, full, Origin::Binder);
            workspace.document_duplicate.as_mut().unwrap().ready_at = Instant::now();
            for _ in 0..=count {
                let _ = ctx.run_ui(Default::default(), |ui| {
                    workspace.document_duplicate_dialog(ui.ctx())
                });
            }
            assert!(workspace.document_duplicate.is_none());
            assert_eq!(
                titles(&workspace.project, draft).len(),
                if full { 4 } else { 22 }
            );
        }
        let (mut workspace, draft, ids) = fixture(&["A", "Inaccessible"]);
        let research = workspace.project.get_mut(ids[1]).unwrap();
        research.external_media =
            Some(PathBuf::from(format!("unavailable-{}.pdf", Uuid::new_v4())));
        let original = workspace.project.clone();
        workspace.request_document_duplication(ids, full, Origin::Binder);
        assert!(
            workspace
                .problem
                .as_ref()
                .unwrap()
                .contains("Could not duplicate documents")
        );
        assert_eq!(titles(&workspace.project, draft), ["A", "Inaccessible"]);
        assert_eq!(reopened(&workspace.project), original);
    }
}

#[test]
fn ddm_t07_single_folder_placement_title_and_focus() {
    for full in [false, true] {
        let (mut workspace, draft, ids) = fixture(&["Scene-5", "Next"]);
        let folder = workspace.project.get_mut(ids[0]).unwrap();
        folder.kind = Kind::Folder;
        folder.children.push(Item::new("Child", Kind::Text));
        workspace.select_binder_row(ids[0], egui::Modifiers::NONE, &ids);
        workspace.apply_tree_action(TreeAction::Duplicate(ids[0], full));
        let copy = &workspace.project.get(draft).unwrap().children[1];
        assert_eq!(copy.title, if full { "Scene-6" } else { "Scene-5" });
        assert_eq!(copy.children.len(), usize::from(full));
        assert_eq!(workspace.selected, Some(copy.id));
    }
}
