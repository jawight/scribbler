use super::*;
use std::path::PathBuf;

struct Fixture {
    directory: PathBuf,
    destination: PathBuf,
    path: PathBuf,
    workspace: Workspace,
    draft: Uuid,
    research: Uuid,
    folder: Uuid,
    group: Uuid,
    leaf: Uuid,
}

impl Fixture {
    fn new() -> Self {
        let directory =
            std::env::temp_dir().join(format!("scribbler-sync-notes-{}", Uuid::new_v4()));
        let destination = directory.join("sync");
        fs::create_dir_all(&destination).unwrap();
        let path = directory.join("Book.scbr");
        let mut project = Project::new("Book");
        let draft = project.items[0].id;
        let research = project.items[1].id;
        let mut folder = Item::new("Nested folder", Kind::Folder);
        let mut group = Item::new("Text group", Kind::Text);
        group.children.push(Item::new("Existing child", Kind::Text));
        let leaf = Item::new("Text leaf", Kind::Text);
        let (folder_id, group_id, leaf_id) = (folder.id, group.id, leaf.id);
        folder.children.push(group);
        project.items[1].children.extend([leaf, folder]);
        project.write(&path).unwrap();
        let mut workspace = Workspace::blank();
        assert!(workspace.open_saved(project, path.clone()));
        Self {
            directory,
            destination,
            path,
            workspace,
            draft,
            research,
            folder: folder_id,
            group: group_id,
            leaf: leaf_id,
        }
    }

    fn configure(&mut self, parent: Option<Uuid>, containers_only: bool) {
        let mut setup = self.workspace.sync_setup();
        setup.config.destination = self.destination.clone();
        setup.config.enabled = true;
        setup.config.draft_enabled = true;
        setup.config.scope = SyncScope::All;
        setup.config.format = SyncFormat::PlainText;
        setup.config.other_format = Some(SyncFormat::PlainText);
        setup.config.other_destination = parent;
        setup.config.other_destination_containers_only = containers_only;
        let sync = self.workspace.prepare_sync(&setup).unwrap();
        assert!(self.workspace.run_sync(sync, None, false));
    }

    fn import(&self, scope: &str, text: &str) {
        fs::write(
            self.destination.join(scope).join(format!("{text}.txt")),
            text,
        )
        .unwrap();
    }

    fn saved(&self) -> Project {
        Project::read(&self.path).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

#[test]
fn end_01_and_04_default_and_scope_gate_and_filtering() {
    use egui::{Event, PointerButton, RawInput, epaint::Shape};

    fn collect_text<'a>(shape: &'a Shape, labels: &mut Vec<&'a str>) {
        match shape {
            Shape::Text(text) => labels.push(text.galley.text()),
            Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect_text(shape, labels)),
            _ => {}
        }
    }

    let fixture = Fixture::new();
    let mut config = fixture.workspace.sync_setup().config;
    assert!(config.other_destination.is_none());
    assert!(config.other_destination_containers_only);
    config.scope = SyncScope::Writing;
    let context = egui::Context::default();
    let draw = |config: &mut SyncConfig, events| {
        let mut state = None;
        let output = context.run_ui(
            RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                state = Some(other_destination_menu(
                    ui,
                    &fixture.workspace.project,
                    config,
                ));
            },
        );
        let (picker, filter) = state.unwrap();
        (output, picker, filter)
    };
    let (output, picker, filter) = draw(&mut config, Vec::new());
    assert!(!picker.enabled() && !filter.enabled());
    let mut labels = Vec::new();
    for shape in &output.shapes {
        collect_text(&shape.shape, &mut labels);
    }
    assert!(labels.contains(&"Research"));
    config.scope = SyncScope::All;
    let click = |config: &mut SyncConfig, pos: egui::Pos2| {
        draw(config, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            draw(
                config,
                vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
    };
    for (containers_only, show_leaf) in [(true, false), (false, true), (true, false)] {
        config.other_destination_containers_only = containers_only;
        let (_, picker, filter) = draw(&mut config, Vec::new());
        assert!(picker.enabled() && filter.enabled());
        let button = context.read_response(picker.id).unwrap().rect.center();
        click(&mut config, button);
        draw(&mut config, Vec::new());
        let (output, _, _) = draw(&mut config, Vec::new());
        let mut labels = Vec::new();
        for shape in &output.shapes {
            collect_text(&shape.shape, &mut labels);
        }
        assert!(labels.contains(&"Nested folder") && labels.contains(&"Text group"));
        assert_eq!(labels.contains(&"Text leaf"), show_leaf, "{labels:?}");
        click(&mut config, button);
    }
    config.scope = SyncScope::Writing;
    let (_, picker, filter) = draw(&mut config, Vec::new());
    assert!(!picker.enabled() && !filter.enabled());
}

#[test]
fn end_02_notes_default_to_research_and_draft_appends_to_draft() {
    let mut fixture = Fixture::new();
    fixture.configure(None, true);
    fixture.import("Notes", "Incoming Research marker");
    fixture.import("Draft", "Incoming Draft marker");
    fixture.configure(None, true);

    let project = fixture.saved();
    let draft = &project.get(fixture.draft).unwrap().children;
    assert_eq!(draft.len(), 2);
    assert_eq!(draft.last().unwrap().text, "Incoming Draft marker");
    let research = &project.get(fixture.research).unwrap().children;
    assert_eq!(research.len(), 3);
    assert_eq!(research.last().unwrap().text, "Incoming Research marker");
}

#[test]
fn end_03_configured_folder_and_text_group_receive_new_notes() {
    for choose_group in [false, true] {
        let mut fixture = Fixture::new();
        let parent = if choose_group {
            fixture.group
        } else {
            fixture.folder
        };
        fixture.configure(Some(parent), true);
        fixture.import("Notes", "Nested document marker");
        fixture.configure(Some(parent), true);
        let project = fixture.saved();
        let children = &project.get(parent).unwrap().children;
        assert_eq!(children.len(), 2);
        assert_eq!(children.last().unwrap().text, "Nested document marker");
        assert_eq!(
            project
                .external_sync_config
                .unwrap()
                .config
                .other_destination,
            Some(parent)
        );
    }
}

#[test]
fn end_04_leaf_destination_remains_selected_after_reopen() {
    let mut fixture = Fixture::new();
    let leaf = fixture.leaf;
    fixture.configure(Some(leaf), false);
    let mut reopened = Workspace::blank();
    assert!(reopened.open_saved(fixture.saved(), fixture.path.clone()));
    let setup = reopened.sync_setup();
    assert_eq!(setup.config.other_destination, Some(leaf));
    assert!(!setup.config.other_destination_containers_only);

    fixture.import("Notes", "Leaf document marker");
    let sync = reopened.prepare_sync(&setup).unwrap();
    assert!(reopened.run_sync(sync, None, false));
    let saved = fixture.saved();
    assert_eq!(
        saved.get(leaf).unwrap().children[0].text,
        "Leaf document marker"
    );
}
