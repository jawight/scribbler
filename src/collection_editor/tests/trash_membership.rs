use super::*;
use crate::{BinderDrop, TreeAction};
use egui::{Color32, Event, FullOutput, PointerButton, Pos2, Rect, epaint::Shape};
use scribbler::project::DocumentIcon;

struct Sidebar(egui::Context);

impl Sidebar {
    fn new(workspace: &mut Workspace, id: Uuid) -> Self {
        workspace.collections.sidebar = Some(id);
        workspace.collections.sidebar_selection.clear();
        workspace.collections.sidebar_anchor = None;
        workspace.collections.sidebar_reveal = true;
        let sidebar = Self(egui::Context::default());
        sidebar.0.enable_accesskit();
        sidebar
            .0
            .global_style_mut(|style| style.animation_time = 0.0);
        sidebar.frame(workspace, Modifiers::NONE, Vec::new());
        sidebar
    }

    fn frame(
        &self,
        workspace: &mut Workspace,
        modifiers: Modifiers,
        events: Vec<Event>,
    ) -> FullOutput {
        self.0.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(650.0, 600.0))),
                modifiers,
                events,
                ..Default::default()
            },
            |ui| workspace.collection_sidebar(ui),
        )
    }

    fn label(&self, workspace: &mut Workspace, title: &str) -> (Pos2, Color32) {
        fn find(shape: &Shape, title: &str) -> Option<(Pos2, Color32)> {
            match shape {
                Shape::Text(text) if text.galley.text() == title => Some((
                    text.pos + text.galley.rect.center().to_vec2(),
                    text.override_text_color.unwrap_or_else(|| {
                        let color = text.galley.job.sections[0].format.color;
                        if color == Color32::PLACEHOLDER {
                            text.fallback_color
                        } else {
                            color
                        }
                    }),
                )),
                Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, title)),
                _ => None,
            }
        }
        self.frame(workspace, Modifiers::NONE, Vec::new())
            .shapes
            .iter()
            .find_map(|shape| find(&shape.shape, title))
            .unwrap_or_else(|| panic!("missing sidebar label {title:?}"))
    }

    fn click(&self, workspace: &mut Workspace, title: &str, modifiers: Modifiers) {
        let output = self.frame(workspace, Modifiers::NONE, Vec::new());
        let pos = crate::toolbar_icons::control_position(&output, title)
            .unwrap_or_else(|| self.label(workspace, title).0);
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        };
        self.frame(
            workspace,
            modifiers,
            vec![Event::PointerMoved(pos), button(true)],
        );
        self.frame(workspace, modifiers, vec![button(false)]);
    }

    fn delete(&self, workspace: &mut Workspace, modifiers: Modifiers) {
        self.frame(
            workspace,
            modifiers,
            vec![Event::Key {
                key: Key::Delete,
                physical_key: Some(Key::Delete),
                pressed: true,
                repeat: false,
                modifiers,
            }],
        );
    }
}

fn lists(workspace: &mut Workspace, first: &[Uuid], second: &[Uuid]) -> [Uuid; 2] {
    [
        standard(workspace, "First", first.to_vec()),
        standard(workspace, "Second", second.to_vec()),
    ]
}

#[test]
fn deleting_a_sidebar_collection_keeps_its_documents_and_closes_the_collection() {
    for saved_search in [false, true] {
        let mut workspace = Workspace::blank();
        let member = workspace.project.items[0].children[0].id;
        workspace.project.get_mut(member).unwrap().title = "Scene one".into();
        let kind = if saved_search {
            CollectionKind::Search {
                query: "Scene one".into(),
                options: SearchOptions::factory(),
            }
        } else {
            CollectionKind::Standard { items: vec![member] }
        };
        let collection = workspace.project.organization_state.get_or_insert_with(Default::default)
            .create_collection("Demo: Scenes", kind);
        workspace.open_in_pane(Some(member), true);
        for pane in [false, true] {
            workspace.open_in_pane(Some(collection), pane);
        }
        let sidebar = Sidebar::new(&mut workspace, collection);
        workspace.switch_sidebar_collection(Some(collection));
        sidebar.click(&mut workspace, "Delete Collection", Modifiers::NONE);

        assert!(!workspace.is_collection(collection));
        assert!(workspace.is_collection(SEARCH_RESULTS));
        assert_eq!(workspace.collections.sidebar, None);
        assert_eq!(workspace.selected, Some(member));
        assert_eq!(workspace.secondary, Some(member));
        assert!(workspace.project.get(member).is_some());
        assert!(!workspace.project.item_is_trashed(member));
        reopen(&mut workspace);
        assert!(!workspace.is_collection(collection));
        assert!(workspace.project.get(member).is_some());
    }
}

fn check_lists(workspace: &Workspace, lists: [Uuid; 2], first: &[Uuid], second: &[Uuid]) {
    assert_eq!(workspace.collection_members(lists[0]), first);
    assert_eq!(workspace.collection_members(lists[1]), second);
}

fn reopen(workspace: &mut Workspace) {
    let path =
        std::env::temp_dir().join(format!("trash-membership-{}.scbr", Uuid::new_v4()));
    workspace.project.write(&path).unwrap();
    let reopened = Project::read(&path);
    if path.is_dir() {
        std::fs::remove_dir_all(&path).unwrap();
    } else {
        std::fs::remove_file(&path).unwrap();
    }
    workspace.project = reopened.unwrap();
}

fn restore(workspace: &mut Workspace, ids: Vec<Uuid>, parent: Uuid) {
    workspace.apply_tree_action(TreeAction::DropItems(ids, parent, BinderDrop::Into, false));
}

fn check_location(
    workspace: &mut Workspace,
    sidebar: &Sidebar,
    member: Uuid,
    path: &str,
    trashed: bool,
) {
    assert_eq!(
        sidebar_binder_location(&workspace.project, member),
        (path.into(), trashed)
    );
    assert!(workspace.project.get(member).is_some());
    sidebar.label(workspace, path);
    fn icon_tint(shape: &Shape, uv: Option<Rect>) -> Option<(Rect, Color32)> {
        match shape {
            Shape::Rect(rect) => {
                let brush = rect.brush.as_ref()?;
                uv.is_none_or(|uv| uv == brush.uv)
                    .then_some((brush.uv, rect.fill))
            }
            Shape::Vec(shapes) => shapes.iter().find_map(|shape| icon_tint(shape, uv)),
            _ => None,
        }
    }

    let sample = egui::Context::default().run_ui(Default::default(), |ui| {
        ui.add(ToolbarIcon::Star.image(ui, Color32::WHITE));
    });
    let (uv, _) = sample
        .shapes
        .iter()
        .find_map(|shape| icon_tint(&shape.shape, None))
        .expect("missing sample icon");
    let output = sidebar.frame(workspace, Modifiers::NONE, Vec::new());
    let (_, icon) = output
        .shapes
        .iter()
        .find_map(|shape| icon_tint(&shape.shape, Some(uv)))
        .expect("missing Lucide star");
    let visuals = sidebar.0.global_style();
    assert_eq!(
        icon,
        if trashed {
            visuals.visuals.weak_text_color()
        } else {
            visuals.visuals.text_color()
        }
    );
}

#[test]
fn tcm_t01_binder_trash_retains_order_and_fades_icon_in_both_lists() {
    let (mut workspace, [a, b, c], _) = fixture();
    workspace.project.get_mut(b).unwrap().icon = Some(DocumentIcon::Star);
    let lists = lists(&mut workspace, &[a, b, c], &[c, b, a]);
    workspace.apply_tree_action(TreeAction::Trash(b));
    check_lists(&workspace, lists, &[a, b, c], &[c, b, a]);
    for list in lists {
        let sidebar = Sidebar::new(&mut workspace, list);
        check_location(&mut workspace, &sidebar, b, "Trash", true);
    }
}

#[test]
fn tcm_t02_reopen_then_restore_refreshes_both_lists_and_persists() {
    let (mut workspace, [a, b, c], [destination, _, _]) = fixture();
    workspace.project.get_mut(b).unwrap().icon = Some(DocumentIcon::Star);
    let lists = lists(&mut workspace, &[a, b, c], &[c, b, a]);
    workspace.apply_tree_action(TreeAction::Trash(b));
    reopen(&mut workspace);
    for list in lists {
        let sidebar = Sidebar::new(&mut workspace, list);
        check_location(&mut workspace, &sidebar, b, "Trash", true);
    }
    check_lists(&workspace, lists, &[a, b, c], &[c, b, a]);

    let active_sidebar = Sidebar::new(&mut workspace, lists[1]);
    restore(&mut workspace, vec![b], destination);
    check_location(
        &mut workspace,
        &active_sidebar,
        b,
        "Draft / Folder A",
        false,
    );
    let other_sidebar = Sidebar::new(&mut workspace, lists[0]);
    check_location(&mut workspace, &other_sidebar, b, "Draft / Folder A", false);
    reopen(&mut workspace);
    check_lists(&workspace, lists, &[a, b, c], &[c, b, a]);
    for list in lists {
        let sidebar = Sidebar::new(&mut workspace, list);
        check_location(&mut workspace, &sidebar, b, "Draft / Folder A", false);
    }
}

#[test]
fn tcm_t03_delete_and_remove_control_unfile_only_active_reference() {
    for keyboard in [false, true] {
        let (mut workspace, [a, b, c], [_, parent, _]) = fixture();
        let lists = lists(&mut workspace, &[a, b, c], &[c, b, a]);
        let sidebar = Sidebar::new(&mut workspace, lists[0]);
        sidebar.click(&mut workspace, "B", Modifiers::NONE);
        if keyboard {
            sidebar.delete(&mut workspace, Modifiers::NONE);
        } else {
            sidebar.click(&mut workspace, "Remove References", Modifiers::NONE);
        }
        check_lists(&workspace, lists, &[a, c], &[c, b, a]);
        assert_eq!(
            ancestor_path(&workspace.project, b).unwrap().last(),
            Some(&parent)
        );
        reopen(&mut workspace);
        check_lists(&workspace, lists, &[a, c], &[c, b, a]);
        assert_eq!(
            ancestor_path(&workspace.project, b).unwrap().last(),
            Some(&parent)
        );
    }
}

#[test]
fn tcm_t04_trash_control_and_keyboard_apply_to_invocation_selection() {
    for keyboard in [false, true] {
        for (last, multi) in [(false, false), (true, false), (false, true)] {
            let (mut workspace, [a, b, c], [destination, _, _]) = fixture();
            let d = Item::new("D", Kind::Text);
            let d_id = d.id;
            workspace.project.items[0].children.push(d);
            workspace.project.get_mut(b).unwrap().icon = Some(DocumentIcon::Star);
            let first = if last {
                [d_id, a, c, b]
            } else {
                [a, b, d_id, c]
            };
            let second = [c, d_id, b, a];
            let lists = lists(&mut workspace, &first, &second);
            let sidebar = Sidebar::new(&mut workspace, lists[0]);
            sidebar.click(&mut workspace, "B", Modifiers::NONE);
            if multi {
                sidebar.click(&mut workspace, "D", Modifiers::COMMAND);
            }
            if keyboard {
                sidebar.delete(&mut workspace, Modifiers::COMMAND);
            } else {
                let member = sidebar
                    .label(&mut workspace, if multi { "D" } else { "B" })
                    .0;
                let output = sidebar.frame(&mut workspace, Modifiers::NONE, Vec::new());
                let trash =
                    crate::toolbar_icons::control_position(&output, "Move to Trash").unwrap();
                assert!(trash.x > member.x && (trash.y - member.y).abs() < 4.0);
                sidebar.click(&mut workspace, "Move to Trash", Modifiers::NONE);
            }
            let selected = if multi { vec![b, d_id] } else { vec![b] };
            let retained: Vec<_> = first
                .into_iter()
                .filter(|id| !selected.contains(id))
                .collect();
            let trash = workspace.project.items[2].id;
            assert_eq!(
                workspace
                    .project
                    .get(trash)
                    .unwrap()
                    .children
                    .iter()
                    .map(|item| item.id)
                    .collect::<Vec<_>>(),
                selected
            );
            check_lists(&workspace, lists, &retained, &second);
            let other = Sidebar::new(&mut workspace, lists[1]);
            check_location(&mut workspace, &other, b, "Trash", true);
            reopen(&mut workspace);
            check_lists(&workspace, lists, &retained, &second);
            check_location(&mut workspace, &other, b, "Trash", true);
            restore(&mut workspace, selected.clone(), destination);
            check_location(&mut workspace, &other, b, "Draft / Folder A", false);
            check_lists(&workspace, lists, &retained, &second);
            for id in selected {
                assert_eq!(
                    ancestor_path(&workspace.project, id).unwrap().last(),
                    Some(&destination)
                );
            }
        }
    }
}

#[test]
fn tcm_t05_folder_move_retains_child_identity_and_independent_reference() {
    let (mut workspace, [a, b, c], [destination, folder, _]) = fixture();
    workspace.project.get_mut(b).unwrap().icon = Some(DocumentIcon::Star);
    let list = standard(&mut workspace, "Child", vec![c, b, a]);
    workspace.apply_tree_action(TreeAction::Trash(folder));
    let sidebar = Sidebar::new(&mut workspace, list);
    check_location(&mut workspace, &sidebar, b, "Trash / Folder B", true);
    assert_eq!(workspace.collection_members(list), [c, b, a]);
    assert_eq!(
        ancestor_path(&workspace.project, b).unwrap().last(),
        Some(&folder)
    );

    restore(&mut workspace, vec![folder], destination);
    check_location(
        &mut workspace,
        &sidebar,
        b,
        "Draft / Folder A / Folder B",
        false,
    );
    assert_eq!(workspace.collection_members(list), [c, b, a]);
    assert_eq!(
        ancestor_path(&workspace.project, b).unwrap().last(),
        Some(&folder)
    );
    assert_eq!(
        ancestor_path(&workspace.project, folder).unwrap().last(),
        Some(&destination)
    );
}

#[test]
fn tcm_t06_ineligible_selections_disable_trash_and_leave_project_intact() {
    for names in [
        &[][..],
        &["Draft"][..],
        &["B"][..],
        &["A", "B"][..],
        &["A", "Draft"][..],
    ] {
        let (mut workspace, [a, b, c], _) = fixture();
        let draft = workspace.project.items[0].id;
        assert!(workspace.project.trash(&[b]));
        let lists = lists(&mut workspace, &[draft, a, b, c], &[c, b, a]);
        let sidebar = Sidebar::new(&mut workspace, lists[0]);
        for (index, name) in names.iter().enumerate() {
            sidebar.click(
                &mut workspace,
                name,
                if index == 0 {
                    Modifiers::NONE
                } else {
                    Modifiers::COMMAND
                },
            );
        }
        assert!(
            !workspace
                .project
                .can_trash(&workspace.collections.sidebar_selection)
        );
        let before = workspace.project.clone();
        sidebar.delete(&mut workspace, Modifiers::COMMAND);
        sidebar.click(&mut workspace, "Move to Trash", Modifiers::NONE);
        assert_eq!(workspace.project, before);
        assert!(!workspace.dirty());
    }
}

#[test]
fn collection_sidebar_icon_commands_use_collection_selection() {
    use crate::toolbar_icons::control_position;

    let (mut workspace, [a, b, c], _) = fixture();
    let list = standard(&mut workspace, "References", vec![b, a, c]);
    let sidebar = Sidebar::new(&mut workspace, list);
    sidebar.click(&mut workspace, "A", Modifiers::NONE);
    sidebar.click(&mut workspace, "B", Modifiers::COMMAND);
    let output = sidebar.frame(&mut workspace, Modifiers::NONE, Vec::new());
    assert!(control_position(&output, "Merge").is_some());

    sidebar.click(&mut workspace, "Documents", Modifiers::NONE);
    let output = sidebar.frame(&mut workspace, Modifiers::NONE, Vec::new());
    for choice in [
        "Duplicate with Subdocuments",
        "Duplicate without Subdocuments",
    ] {
        assert!(control_position(&output, choice).is_some(), "{choice}");
    }
    sidebar.click(&mut workspace, "Documents", Modifiers::NONE);
    sidebar.click(&mut workspace, "Open Selected", Modifiers::NONE);
    let location = workspace.collection_location(false).unwrap();
    assert_eq!(location.primary, list);
    assert_eq!(location.selection, [b, a]);

    sidebar.click(&mut workspace, "Merge", Modifiers::NONE);
    let _ = sidebar.0.run_ui(Default::default(), |ui| {
        workspace.document_merge_dialog(ui.ctx());
    });
    assert!(workspace.problem.is_none());
    assert_eq!(sidebar_binder_location(&workspace.project, a).0, "Trash");
    assert_eq!(
        sidebar_binder_location(&workspace.project, b).0,
        "Draft / Folder B"
    );
    assert_eq!(
        sidebar_binder_location(&workspace.project, c).0,
        "Draft / Folder C"
    );
}
