use super::*;
use crate::collection_editor::SidebarRouting;
use egui::{Event, FullOutput, Pos2};
use scribbler::{interchange, organization::CardArrangement, project::Attachment};
use std::{fs, path::PathBuf};

struct Fixture {
    workspace: Workspace,
    folder: Uuid,
    parent: Uuid,
    direct: Uuid,
    nested_folder: Uuid,
    nested: Uuid,
    media: Uuid,
    leaf: Uuid,
}

impl Fixture {
    fn new() -> Self {
        let mut workspace = Workspace::blank();
        workspace.preferences.treat_text_parents_as_folders = false;
        let folder = Item::new("F Folder", Kind::Folder);
        let mut parent = text("P Parent", "Parent manuscript");
        let direct = text("A Direct", "Direct manuscript");
        let mut nested_folder = Item::new("B Nested folder", Kind::Folder);
        let nested = text("C Nested text", "Nested manuscript");
        let mut media = Item::new("Media child", Kind::Text);
        media.attachments.push(Attachment {
            name: "fixture.pdf".into(),
            data_base64: "JVBERi0xLjQ=".into(),
        });
        let leaf = text("L Leaf", "Leaf manuscript");
        let fixture_ids = [
            folder.id,
            parent.id,
            direct.id,
            nested_folder.id,
            nested.id,
            media.id,
            leaf.id,
        ];
        nested_folder.children.push(nested);
        parent.children.extend([direct, nested_folder, media]);
        workspace.project.items[0]
            .children
            .extend([folder, parent, leaf]);
        let [folder, parent, direct, nested_folder, nested, media, leaf] = fixture_ids;
        Self {
            workspace,
            folder,
            parent,
            direct,
            nested_folder,
            nested,
            media,
            leaf,
        }
    }
}

fn text(title: &str, manuscript: &str) -> Item {
    let mut document = Item::new(title, Kind::Text);
    document.text = manuscript.into();
    document
}

fn binder(workspace: &mut Workspace, id: Uuid) {
    workspace.select_binder_row(id, egui::Modifiers::NONE, &[]);
}

fn key(key: egui::Key) -> Vec<Event> {
    vec![Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    }]
}

fn frame(workspace: &mut Workspace, ctx: &egui::Context, events: Vec<Event>) -> FullOutput {
    let modifiers = events
        .iter()
        .find_map(|event| match event {
            Event::Key { modifiers, .. } => Some(*modifiers),
            _ => None,
        })
        .unwrap_or_default();
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(1200.0, 1500.0),
            )),
            modifiers,
            events,
            ..Default::default()
        },
        |ui| {
            workspace.editor_view_shortcuts(ui);
            ui.horizontal(|ui| workspace.workspace_menu(ui));
            ui.horizontal(|ui| workspace.workspace_view_buttons(ui));
            workspace.editor(ui, workspace.active_secondary);
        },
    )
}

fn position(output: &FullOutput, label: &str) -> Option<Pos2> {
    output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text() == label => {
            Some(text.visual_bounding_rect().center())
        }
        _ => None,
    })
}

fn click(workspace: &mut Workspace, ctx: &egui::Context, label: &str, output: &FullOutput) {
    let pos = position(output, label).unwrap_or_else(|| panic!("Missing label {label:?}"));
    let pointer = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        workspace,
        ctx,
        vec![Event::PointerMoved(pos), pointer(true)],
    );
    frame(workspace, ctx, vec![pointer(false)]);
}

fn assert_view(workspace: &Workspace, secondary: bool, owner: Uuid, expected: View) {
    assert_eq!(workspace.pane_location(secondary).unwrap().primary, owner);
    assert_eq!(workspace.editor_mode(secondary), Some(expected));
}

#[test]
fn tgn_01_control_menu_and_shortcut_keep_the_parent() {
    let Fixture {
        mut workspace,
        folder,
        parent,
        direct,
        nested_folder,
        media,
        ..
    } = Fixture::new();
    let ctx = egui::Context::default();
    ctx.global_style_mut(|style| style.animation_time = 0.0);
    binder(&mut workspace, folder);
    assert_view(&workspace, false, folder, View::Corkboard);
    binder(&mut workspace, parent);
    let document = frame(&mut workspace, &ctx, vec![]);
    assert_view(&workspace, false, parent, View::Document);
    assert!(position(&document, "Parent manuscript").is_some());

    click(&mut workspace, &ctx, "Corkboard", &document);
    let board = frame(&mut workspace, &ctx, vec![]);
    assert_view(&workspace, false, parent, View::Corkboard);
    for label in ["P Parent", "A Direct", "B Nested folder", "Media child"] {
        assert!(position(&board, label).is_some(), "{label}");
    }
    assert!(position(&board, "C Nested text").is_none());

    click(&mut workspace, &ctx, "View", &board);
    let menu = frame(&mut workspace, &ctx, vec![]);
    let outline_options: Vec<_> = menu
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Outline" => {
                Some(text.visual_bounding_rect().center())
            }
            _ => None,
        })
        .collect();
    let control = position(&board, "Outline").unwrap();
    let outline_menu = outline_options
        .into_iter()
        .find(|point| point.distance(control) > 2.0)
        .unwrap();
    let pointer = |pressed| Event::PointerButton {
        pos: outline_menu,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        &mut workspace,
        &ctx,
        vec![Event::PointerMoved(outline_menu), pointer(true)],
    );
    frame(&mut workspace, &ctx, vec![pointer(false)]);
    let outline = frame(&mut workspace, &ctx, vec![]);
    assert_view(&workspace, false, parent, View::Outline);
    assert!(position(&outline, "P Parent").is_some());
    click(&mut workspace, &ctx, "▸", &outline);
    let expanded = frame(&mut workspace, &ctx, vec![]);
    for label in [
        "A Direct",
        "B Nested folder",
        "C Nested text",
        "Media child",
    ] {
        assert!(position(&expanded, label).is_some(), "{label}");
    }
    assert!(
        position(&expanded, "C Nested text").unwrap().y
            > position(&expanded, "B Nested folder").unwrap().y
    );

    frame(&mut workspace, &ctx, key(egui::Key::Num3));
    assert_view(&workspace, false, parent, View::Document);
    let board = frame(&mut workspace, &ctx, key(egui::Key::Num2));
    assert_view(&workspace, false, parent, View::Corkboard);
    for label in ["A Direct", "B Nested folder", "Media child"] {
        assert!(position(&board, label).is_some(), "{label}");
    }
    assert!(position(&board, "C Nested text").is_none());
    let children = &workspace.project.get(parent).unwrap().children;
    assert!(
        children
            .iter()
            .map(|child| child.id)
            .eq([direct, nested_folder, media])
    );
}

#[test]
fn project_toolbar_active_outline_returns_folder_to_its_document() {
    let Fixture { mut workspace, folder, .. } = Fixture::new();
    workspace.project.get_mut(folder).unwrap().text = "Folder manuscript".into();
    let ctx = egui::Context::default();
    binder(&mut workspace, folder);
    let board = frame(&mut workspace, &ctx, vec![]);
    click(&mut workspace, &ctx, "Outline", &board);
    let outline = frame(&mut workspace, &ctx, vec![]);
    assert_view(&workspace, false, folder, View::Outline);
    click(&mut workspace, &ctx, "Outline", &outline);
    let document = frame(&mut workspace, &ctx, vec![]);
    assert_view(&workspace, false, folder, View::Document);
    assert!(position(&document, "Folder manuscript").is_some());
    click(&mut workspace, &ctx, "Outline", &document);
    assert_view(&workspace, false, folder, View::Outline);
}

#[test]
fn tgn_02_scrivenings_flattens_text_descendants_and_toggles_back() {
    let Fixture {
        mut workspace,
        parent,
        direct,
        nested,
        ..
    } = Fixture::new();
    let ctx = egui::Context::default();
    binder(&mut workspace, parent);
    frame(&mut workspace, &ctx, vec![]);
    for (include, expected) in [
        (false, vec![direct, nested]),
        (true, vec![parent, direct, nested]),
    ] {
        workspace.preferences.scrivenings.include_group_text = include;
        let output = frame(&mut workspace, &ctx, key(egui::Key::Num1));
        assert_view(&workspace, false, parent, View::Scrivenings);
        assert_eq!(workspace.formatting_editors.continuous[0], expected);
        let first = expected[0];
        assert_eq!(workspace.scrivenings_sessions[0].current, Some(first));
        let state =
            egui::text_edit::TextEditState::load(&ctx, crate::scrivenings::body_id(first, false));
        let caret = state.and_then(|state| state.cursor.char_range());
        eprintln!(
            "TGN-02 include enclosing text {include}, initial section {first}, caret {caret:?}"
        );
        assert!(position(&output, "Direct manuscript").is_some());
        assert!(position(&output, "Nested manuscript").is_some());

        let output = frame(&mut workspace, &ctx, key(egui::Key::Num1));
        assert_view(&workspace, false, parent, View::Document);
        assert!(position(&output, "Parent manuscript").is_some());
    }
}

#[test]
fn tgn_03_leaf_keeps_manuscript_when_empty_corkboard_adds_first_child() {
    let Fixture {
        mut workspace,
        leaf,
        ..
    } = Fixture::new();
    let ctx = egui::Context::default();
    binder(&mut workspace, leaf);
    let output = frame(&mut workspace, &ctx, key(egui::Key::Num3));
    assert_view(&workspace, false, leaf, View::Outline);
    assert!(position(&output, "This group is empty.").is_some());
    let output = frame(&mut workspace, &ctx, key(egui::Key::Num1));
    assert_view(&workspace, false, leaf, View::Document);
    assert!(position(&output, "Leaf manuscript").is_some());

    let output = frame(&mut workspace, &ctx, key(egui::Key::Num2));
    assert_view(&workspace, false, leaf, View::Corkboard);
    assert!(position(&output, "This group is empty.").is_some());
    click(&mut workspace, &ctx, "This group is empty.", &output);
    let output = frame(&mut workspace, &ctx, key(egui::Key::N));
    assert_view(&workspace, false, leaf, View::Corkboard);
    assert!(position(&output, "Untitled Text").is_some());
    let original = workspace.project.get(leaf).unwrap();
    assert_eq!(original.kind, Kind::Text);
    assert_eq!(original.text, "Leaf manuscript");
    assert_eq!(original.children.len(), 1);
    assert_eq!(original.children[0].kind, Kind::Text);
}

#[test]
fn tgn_04_receiving_split_uses_its_own_group_preference() {
    let Fixture {
        mut workspace,
        folder,
        parent,
        leaf,
        ..
    } = Fixture::new();
    let ctx = egui::Context::default();
    workspace.preferences.treat_text_parents_as_folders = true;
    binder(&mut workspace, folder);
    workspace.open_in_pane(Some(folder), true);
    frame(&mut workspace, &ctx, key(egui::Key::Num3));
    assert_view(&workspace, false, folder, View::Corkboard);
    assert_view(&workspace, true, folder, View::Outline);
    for (secondary, preference) in [(false, View::Corkboard), (true, View::Outline)] {
        workspace.collections.routing = if secondary {
            SidebarRouting::Other
        } else {
            SidebarRouting::Primary
        };
        binder(&mut workspace, parent);
        assert_view(&workspace, secondary, parent, preference);
        binder(&mut workspace, leaf);
        assert_view(&workspace, secondary, leaf, View::Document);
    }

    binder(&mut workspace, parent);
    frame(&mut workspace, &ctx, key(egui::Key::Num3));
    assert_view(&workspace, true, parent, View::Document);
    binder(&mut workspace, leaf);
    binder(&mut workspace, parent);
    assert_view(&workspace, true, parent, View::Document);
    frame(&mut workspace, &ctx, key(egui::Key::Num3));
    binder(&mut workspace, leaf);

    workspace.preferences.treat_text_parents_as_folders = false;
    workspace.collections.routing = SidebarRouting::Primary;
    workspace.active_secondary = false;
    binder(&mut workspace, parent);
    assert_view(&workspace, false, parent, View::Document);
    frame(&mut workspace, &ctx, key(egui::Key::Num3));
    assert_view(&workspace, false, parent, View::Outline);
    assert_eq!(workspace.preferred_group_view(false), View::Corkboard);
    binder(&mut workspace, folder);
    assert_view(&workspace, false, folder, View::Outline);
    assert_view(&workspace, true, leaf, View::Document);
    assert_eq!(workspace.preferred_group_view(true), View::Outline);

    binder(&mut workspace, parent);
    frame(&mut workspace, &ctx, key(egui::Key::Num2));
    workspace.select_binder_row(leaf, egui::Modifiers::SHIFT, &[parent, leaf]);
    assert_eq!(workspace.binder_selection, [parent, leaf]);
    assert_eq!(workspace.editor_mode(false), Some(View::Corkboard));
}

struct TempDirectory(PathBuf);

impl TempDirectory {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!("scribbler-tgn-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        Self(directory)
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn tgn_05_ordinary_navigation_uses_manuscript_after_history_and_reopen() {
    let Fixture {
        mut workspace,
        parent,
        direct,
        leaf,
        ..
    } = Fixture::new();
    let ctx = egui::Context::default();
    binder(&mut workspace, parent);
    let board = frame(&mut workspace, &ctx, key(egui::Key::Num2));
    click(&mut workspace, &ctx, "A Direct", &board);
    assert_eq!(workspace.board.merge_selection(parent, false), [direct]);

    binder(&mut workspace, leaf);
    assert_view(&workspace, false, leaf, View::Document);
    workspace.step_pane_history(false, false);
    assert_view(&workspace, false, parent, View::Document);
    workspace.step_pane_history(false, true);
    assert_view(&workspace, false, leaf, View::Document);
    binder(&mut workspace, parent);
    assert_view(&workspace, false, parent, View::Document);
    frame(&mut workspace, &ctx, key(egui::Key::Num3));
    assert_view(&workspace, false, parent, View::Outline);

    let directory = TempDirectory::new();
    let path = directory.0.join("Navigation.scbr");
    workspace.project.write(&path).unwrap();
    workspace.path = Some(path);
    let mut reopened = Workspace::blank();
    reopened.preferences = workspace.preferences.clone();
    reopened.restore_project_session(workspace.workspace_session().unwrap());
    assert_view(&reopened, false, parent, View::Document);
    assert_eq!(reopened.preferred_group_view(false), View::Corkboard);
    eprintln!(
        "TGN-05 Back, Forward, and reopen display manuscripts. No child view is visible for selection or scroll restore. Preferred mode is Corkboard."
    );
}

#[test]
fn tgn_06_ordinary_corkboard_command_uses_imported_freeform_position() {
    let directory = TempDirectory::new();
    let package = directory.0.join("Fixture.scriv");
    fs::create_dir_all(package.join("Files/Data")).unwrap();
    fs::write(package.join("Files/version.txt"), "23").unwrap();
    let [draft, parent, moved, anchor, research, trash] =
        std::array::from_fn::<_, 6, _>(|_| Uuid::new_v4());
    fs::write(package.join("Fixture.scrivx"), format!(r#"<ScrivenerProject Version="2.0"><Binder>
      <BinderItem UUID="{draft}" ID="1" Type="DraftFolder"><Children>
        <BinderItem UUID="{parent}" ID="2" Type="Text"><Title>Imported parent</Title>
          <CorkboardAndOutliner><CorkboardSettings><Arrangement>Freeform</Arrangement><FreeformCorkboardDocuments>
            <IndexCardBinderUUID Position="1.25,0.5">{moved}</IndexCardBinderUUID>
            <IndexCardBinderUUID Position="0,0">{anchor}</IndexCardBinderUUID>
          </FreeformCorkboardDocuments></CorkboardSettings></CorkboardAndOutliner><Children>
            <BinderItem UUID="{moved}" ID="3" Type="Text"><Title>Moved card</Title></BinderItem>
            <BinderItem UUID="{anchor}" ID="4" Type="Text"><Title>Fixed card</Title></BinderItem>
          </Children>
        </BinderItem>
      </Children></BinderItem>
      <BinderItem UUID="{research}" ID="5" Type="ResearchFolder"/>
      <BinderItem UUID="{trash}" ID="6" Type="TrashFolder"/>
    </Binder></ScrivenerProject>"#)).unwrap();
    let body = package.join("Files/Data").join(parent.to_string());
    fs::create_dir(&body).unwrap();
    fs::write(
        body.join("content.rtf"),
        r"{\rtf1\ansi Imported manuscript}",
    )
    .unwrap();

    let project = interchange::import_scrivener(&package).unwrap();
    let manuscript = project.get(parent).unwrap().text.clone();
    assert_eq!(manuscript.trim(), "Imported manuscript");
    let mut workspace = Workspace::blank();
    workspace.load(project, directory.0.join("Imported.scbr"));
    workspace.preferences.treat_text_parents_as_folders = false;
    let ctx = egui::Context::default();
    binder(&mut workspace, parent);
    frame(&mut workspace, &ctx, vec![]);
    assert_view(&workspace, false, parent, View::Document);
    let original = workspace.project.group_views.clone();

    for _ in 0..2 {
        let board = frame(&mut workspace, &ctx, key(egui::Key::Num2));
        assert_view(&workspace, false, parent, View::Corkboard);
        assert_eq!(
            workspace.project.group_views.arrangement(parent),
            Some(CardArrangement::Freeform)
        );
        let moved_text = position(&board, "Moved card").unwrap();
        let anchor_text = position(&board, "Fixed card").unwrap();
        let width = original.card_sizing(false).width as f32;
        assert!(((moved_text.y - anchor_text.y) - width * 0.5).abs() < 1.0);
        assert!(((moved_text.x - anchor_text.x) - width * 1.25).abs() < 10.0);
        frame(&mut workspace, &ctx, key(egui::Key::Num2));
        assert_view(&workspace, false, parent, View::Document);
    }
    let item = workspace.project.get(parent).unwrap();
    assert_eq!(
        item.children.iter().map(|card| card.id).collect::<Vec<_>>(),
        [moved, anchor]
    );
    assert_eq!(item.text, manuscript);
    assert_eq!(workspace.project.group_views, original);
}

#[test]
fn gvl_01_locked_container_retains_cards_independent_of_binder_navigation_and_split_defaults() {
    let Fixture { mut workspace, folder, nested_folder, .. } = Fixture::new();
    let ctx = egui::Context::default();
    binder(&mut workspace, folder);
    workspace.toggle_group_view_lock(false);
    let output = frame(&mut workspace, &ctx, vec![]);
    assert!(position(&output, "Corkboard 🔒").is_some());

    binder(&mut workspace, nested_folder);
    let output = frame(&mut workspace, &ctx, key(egui::Key::Num3));
    assert_view(&workspace, false, nested_folder, View::Outline);
    assert!(position(&output, "Corkboard 🔒").is_none());
    for id in [folder, nested_folder, folder] {
        binder(&mut workspace, id);
        assert_view(&workspace, false, id, if id == folder { View::Corkboard } else { View::Outline });
    }

    workspace.open_in_pane(Some(folder), true);
    workspace.set_preferred_group_view(true, View::Scrivenings);
    assert_view(&workspace, true, folder, View::Corkboard);
    assert_eq!(workspace.preferred_group_view(false), View::Outline);
    assert_eq!(workspace.preferred_group_view(true), View::Scrivenings);
    assert_eq!(workspace.editor_lock.panes, [false, false]);
}

#[test]
fn gvl_02_reopen_and_unlock_restore_ordinary_navigation() {
    let Fixture { mut workspace, folder, nested_folder, .. } = Fixture::new();
    let ctx = egui::Context::default();
    binder(&mut workspace, folder);
    workspace.toggle_group_view_lock(false);
    frame(&mut workspace, &ctx, key(egui::Key::Num1));
    assert_eq!(workspace.project.get(folder).unwrap().locked_group_view, Some(View::Scrivenings));
    binder(&mut workspace, nested_folder);
    assert_view(&workspace, false, nested_folder, View::Scrivenings);
    frame(&mut workspace, &ctx, key(egui::Key::Num3));
    assert_view(&workspace, false, nested_folder, View::Outline);

    let directory = TempDirectory::new();
    let path = directory.0.join("Group View.scbr");
    assert!(workspace.save_project_at(path, false, false));
    let mut reopened = Workspace::blank();
    reopened.restore_project_session(workspace.workspace_session().unwrap());
    binder(&mut reopened, folder);
    assert_view(&reopened, false, folder, View::Scrivenings);
    reopened.toggle_group_view_lock(false);
    assert!(reopened.project.get(folder).unwrap().locked_group_view.is_none());
    reopened.choose_editor_view(false, View::Outline);
    binder(&mut reopened, nested_folder);
    assert_view(&reopened, false, nested_folder, View::Outline);
    binder(&mut reopened, folder);
    assert_view(&reopened, false, folder, View::Outline);
}

#[test]
fn gvl_03_duplicate_and_template_inherit_independent_group_modes() {
    use scribbler::templates::NewDocument;

    let Fixture { mut workspace, folder, parent, .. } = Fixture::new();
    binder(&mut workspace, folder);
    workspace.toggle_group_view_lock(false);
    let duplicate = workspace.project.duplicate_item(folder, true).unwrap();
    binder(&mut workspace, duplicate);
    assert_view(&workspace, false, duplicate, View::Corkboard);
    workspace.choose_editor_view(false, View::Outline);
    assert_eq!(workspace.project.get(duplicate).unwrap().locked_group_view, Some(View::Outline));
    assert_eq!(workspace.project.get(folder).unwrap().locked_group_view, Some(View::Corkboard));

    workspace.preferences.treat_text_parents_as_folders = true;
    let draft = workspace.project.items[0].id;
    let templates = Item::new("Templates", Kind::Folder);
    let templates_id = templates.id;
    assert!(workspace.project.insert(templates, draft, None));
    assert!(workspace.project.move_into(&[parent], templates_id, None));
    assert!(workspace.project.set_template_group(Some(templates_id)));
    binder(&mut workspace, parent);
    let ctx = egui::Context::default();
    workspace.choose_editor_view(false, View::Document);
    workspace.toggle_group_view_lock(false);
    let output = frame(&mut workspace, &ctx, vec![]);
    assert!(position(&output, "Container Text 🔒").is_none());
    let instance = workspace.project.add_text_child_from_template(
        draft, "New instance", NewDocument::Template(parent),
    ).unwrap();
    binder(&mut workspace, instance);
    assert_view(&workspace, false, instance, View::Document);
    workspace.choose_editor_view(false, View::Scrivenings);
    assert_eq!(workspace.project.get(instance).unwrap().locked_group_view, Some(View::Scrivenings));
    assert_eq!(workspace.project.get(parent).unwrap().locked_group_view, Some(View::Document));
}

#[test]
fn gvl_collection_reopens_in_remembered_mode_and_temporary_selections_cannot_lock() {
    use scribbler::organization::CollectionKind;

    let Fixture { mut workspace, folder, parent, leaf, .. } = Fixture::new();
    let ctx = egui::Context::default();
    binder(&mut workspace, leaf);
    assert!(workspace.group_view_lock_target(false).is_none());
    binder(&mut workspace, parent);
    assert!(workspace.group_view_lock_target(false).is_none());
    workspace.preferences.treat_text_parents_as_folders = true;
    assert!(workspace.group_view_lock_target(false).is_some());
    workspace.select_binder_row(leaf, egui::Modifiers::SHIFT, &[parent, leaf]);
    assert!(workspace.group_view_lock_target(false).is_none());

    let collection = workspace.project.organization_state.get_or_insert_with(Default::default)
        .create_collection("Collection", CollectionKind::Standard { items: vec![leaf, parent] });
    workspace.open_in_pane(Some(collection), false);
    workspace.open_in_pane(Some(collection), true);
    workspace.active_secondary = false;
    workspace.toggle_group_view_lock(false);
    assert!(position(&frame(&mut workspace, &ctx, vec![]), "Corkboard 🔒").is_some());
    let output = frame(&mut workspace, &ctx, key(egui::Key::Num1));
    assert!(position(&output, "Combined Editor 🔒").is_some());
    assert_view(&workspace, false, collection, View::Scrivenings);
    assert_view(&workspace, true, collection, View::Scrivenings);
    assert_eq!(workspace.formatting_editors.continuous[0], [leaf, parent]);
    workspace.open_in_pane(Some(folder), false);
    assert_view(&workspace, false, folder, View::Scrivenings);
    workspace.choose_editor_view(false, View::Outline);
    workspace.open_in_pane(Some(collection), false);
    assert_view(&workspace, false, collection, View::Scrivenings);

    let directory = TempDirectory::new();
    let path = directory.0.join("Collection lock.scbr");
    assert!(workspace.save_project_at(path, false, false));
    let mut reopened = Workspace::blank();
    reopened.restore_project_session(workspace.workspace_session().unwrap());
    reopened.open_in_pane(Some(collection), false);
    assert_view(&reopened, false, collection, View::Scrivenings);
    reopened.toggle_group_view_lock(false);
    reopened.choose_editor_view(false, View::Outline);
    assert_view(&reopened, false, collection, View::Outline);
    let organization = reopened.project.organization_state.as_ref().unwrap();
    assert!(organization.collection(collection).unwrap().locked_group_view.is_none());
}
