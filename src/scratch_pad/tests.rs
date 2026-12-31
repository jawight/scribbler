use super::*;
use std::{fs, path::Path};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("scribbler-scratch-test-{}", Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn folder(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir(&path).unwrap();
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn plain_settings(folder: &Path) -> Settings {
    Settings {
        folder: Some(folder.to_owned()),
        format: Format::Plain,
        extension: "memo".into(),
        ..Default::default()
    }
}

#[test]
fn scratch_pad_a01_project_independent_open_and_session_settings() {
    let fixture = Fixture::new();
    let folder = fixture.folder("notes");
    let settings_path = fixture.0.join("scratch-pad.json");
    let mut settings = plain_settings(&folder);
    let selected = settings.create().unwrap();
    settings.create().unwrap();
    settings.selection = Some(selected.path.clone());
    settings.zoom = 125.0;
    settings.divider = 180.0;
    settings.size = [650.0, 420.0];
    settings.position = Some([12.0, 47.0]);
    assert_eq!(settings.shortcut.unwrap().label(), "⇧⌘Return");
    settings.shortcut = Shortcut::from_event(
        Key::K,
        Modifiers {
            shift: true,
            command: true,
            mac_cmd: true,
            ..Modifiers::NONE
        },
    );
    settings.write(&settings_path).unwrap();

    let mut pad = ScratchPad::new(Some(fixture.0.join("preferences.json")));
    pad.open_panel();
    assert!(pad.open);
    assert!(pad.focus_list);
    assert_eq!(pad.settings.selection, Some(selected.path));
    assert_eq!(pad.notes.len(), 2);
    assert_eq!(pad.settings.zoom, 125.0);
    assert_eq!(pad.settings.divider, 180.0);
    assert_eq!(pad.settings.size, [650.0, 420.0]);
    assert_eq!(pad.settings.position, Some([12.0, 47.0]));
    assert_eq!(pad.settings.shortcut.unwrap().label(), "⇧⌘K");
    pad.settings.shortcut = None;
    pad.persist();
    assert!(Settings::read(&settings_path).unwrap().shortcut.is_none());
}

#[test]
fn scratch_pad_a01_native_geometry_only_affects_builder_on_reopen() {
    let fixture = Fixture::new();
    let mut pad = ScratchPad {
        settings: plain_settings(&fixture.0),
        ..Default::default()
    };
    pad.settings.position = Some([80.0, 320.0]);
    pad.settings.size = [620.0, 410.0];
    pad.open_panel();

    let initial = pad.opening_builder();
    let viewport = egui::ViewportInfo {
        outer_rect: Some(egui::Rect::from_min_size(
            egui::pos2(110.0, 355.0),
            egui::vec2(660.0, 450.0),
        )),
        inner_rect: Some(egui::Rect::from_min_size(
            egui::pos2(110.0, 384.0),
            egui::vec2(660.0, 421.0),
        )),
        ..Default::default()
    };
    for _ in 0..40 {
        pad.remember_geometry(&viewport);
        let builder = pad.opening_builder();
        assert_eq!(builder.position, initial.position);
        assert_eq!(builder.inner_size, initial.inner_size);
    }
    pad.remember_geometry(&egui::ViewportInfo::default());
    assert_eq!(pad.settings.position, Some([110.0, 355.0]));
    assert_eq!(pad.settings.size, [660.0, 421.0]);

    pad.close_panel();
    pad.open_panel();
    let reopened = pad.opening_builder();
    assert_eq!(reopened.position, Some(egui::pos2(110.0, 355.0)));
    assert_eq!(reopened.inner_size, Some(egui::vec2(660.0, 421.0)));
}

#[test]
fn scratch_pad_a02_note_formats_refresh_and_retained_failed_edit() {
    let fixture = Fixture::new();
    let settings = plain_settings(&fixture.0);
    let first = settings.create().unwrap();
    let second = settings.create().unwrap();
    assert!(first.rename(&second.title()).is_err());
    assert!(first.rename("../invalid").is_err());
    let first = first.rename("First").unwrap();
    first
        .save(&Body {
            text: "edited".into(),
            rich: None,
        })
        .unwrap();
    assert_eq!(first.read().unwrap().text, "edited");

    let mut pad = ScratchPad {
        settings,
        ..Default::default()
    };
    pad.settings.selection = Some(first.path.clone());
    pad.refresh();
    let external = fixture.0.join("External.memo");
    fs::write(&external, "External").unwrap();
    fs::write(&first.path, "Externally replaced").unwrap();
    pad.refresh();
    assert!(pad.notes.iter().any(|note| note.path == external));
    assert_eq!(
        pad.editing.as_ref().unwrap().body.text,
        "Externally replaced"
    );

    for format in [Format::Rtf, Format::Rtfd] {
        pad.settings.format = format;
        let note = pad.settings.create().unwrap();
        assert!(note.path.exists());
        let body = Body {
            text: "Some text\nWith café 📝".into(),
            rich: None,
        };
        note.save(&body).unwrap();
        #[cfg(target_os = "macos")]
        assert_eq!(note.read().unwrap().text, body.text);
    }
    pad.settings.set_extension(".notes".into()).unwrap();
    pad.refresh();
    assert_eq!(pad.notes.len(), 5);
    pad.settings.format = Format::Plain;
    let new_format = pad.settings.create().unwrap();
    assert_eq!(new_format.path.extension().unwrap(), "notes");
    fs::remove_file(&first.path).unwrap();
    let editing = pad.editing.as_mut().unwrap();
    editing.body.text = "unsaved".into();
    editing.dirty = true;
    assert!(!pad.save());
    assert!(
        pad.problem
            .as_deref()
            .unwrap()
            .contains("Cannot save the note")
    );
    assert_eq!(pad.editing.as_ref().unwrap().body.text, "unsaved");
    pad.refresh();
    assert!(pad.editing.as_ref().unwrap().dirty);
}

#[test]
fn scratch_pad_a03_setup_copy_move_switch_and_failed_migration() {
    let fixture = Fixture::new();
    let old = fixture.folder("old");
    let copy = fixture.folder("copy");
    let moved = fixture.folder("moved");
    let collision = fixture.folder("collision");
    let mut settings = Settings {
        format: Format::Plain,
        ..Default::default()
    };
    settings.change_folder(&old, Migration::Switch).unwrap();
    settings.change_folder(&copy, Migration::Copy).unwrap();
    settings.change_folder(&old, Migration::Switch).unwrap();
    let note = settings.create().unwrap().rename("A").unwrap();
    let second = settings.create().unwrap().rename("B").unwrap();
    settings.change_folder(&copy, Migration::Copy).unwrap();
    assert!(note.path.is_file());
    assert!(copy.join("A.txt").is_file());
    settings.change_folder(&moved, Migration::Move).unwrap();
    assert!(!copy.join("A.txt").exists());
    assert!(moved.join("A.txt").is_file());
    settings.change_folder(&old, Migration::Switch).unwrap();
    assert!(moved.join("A.txt").is_file());
    fs::write(collision.join("B.txt"), "keep").unwrap();
    let error = settings
        .change_folder(&collision, Migration::Move)
        .unwrap_err();
    assert!(error.to_string().contains("Inspect both folders"));
    assert!(!note.path.exists());
    assert!(collision.join("A.txt").exists());
    assert!(second.path.is_file());
    assert_eq!(fs::read_to_string(collision.join("B.txt")).unwrap(), "keep");
    let error = settings
        .change_folder(&second.path, Migration::Switch)
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Cannot access the destination folder")
    );
    assert_eq!(
        settings.folder.as_deref(),
        Some(old.canonicalize().unwrap().as_path())
    );
}

#[test]
fn scratch_pad_a04_append_import_and_project_destinations() {
    let fixture = Fixture::new();
    let settings = plain_settings(&fixture.0);
    let original = settings.create().unwrap().rename("A Rich Note").unwrap();
    original
        .save(&Body {
            text: "note".into(),
            rich: None,
        })
        .unwrap();
    let mut project = Project::new("Destination");
    let other = Project::new("Other");
    let research = project.items[1].id;
    let draft = project.items[0].id;
    let document = Item::new("Text destination", Kind::Text);
    let target = document.id;
    assert!(project.insert(document, draft, None));
    let mut rich = scribbler::rich_text::RichText::default();
    use scribbler::rich_text::{CharacterFormat, FormatChange};
    assert!(rich.apply("note", 0..4, FormatChange::Bold(true)));
    let body = Body {
        text: "note".into(),
        rich: Some(rich.clone()),
    };
    let transfer = Transfer {
        project: project.id,
        target,
        kind: TransferKind::Append,
    };
    for separator in Separator::ALL {
        let target = project.get_mut(target).unwrap();
        target.text = "base".into();
        target.rich_text = None;
        assert!(
            transfer_notes(
                &mut project,
                transfer,
                vec![(original.title(), body.clone())],
                separator.text(" — ")
            )
            .unwrap()
        );
        let item = project.get(transfer.target).unwrap();
        let prefix = format!("base{}", separator.text(" — "));
        assert_eq!(item.text, format!("{prefix}note"));
        assert_eq!(
            item.rich_text.as_ref().unwrap().format_at(prefix.len()),
            CharacterFormat {
                bold: true,
                ..Default::default()
            }
        );
    }
    let empty_project = transfer_notes(
        &mut project,
        Transfer {
            target: Uuid::new_v4(),
            ..transfer
        },
        vec![],
        "",
    );
    assert!(empty_project.is_err());
    project.get_mut(target).unwrap().text.clear();
    project.get_mut(target).unwrap().rich_text = None;
    assert!(
        transfer_notes(
            &mut project,
            transfer,
            vec![
                ("A".into(), body.clone()),
                ("Empty".into(), Body::default())
            ],
            "\n"
        )
        .unwrap()
    );
    assert_eq!(project.get(target).unwrap().text, "note");
    assert!(
        transfer_notes(
            &mut project,
            Transfer {
                target: research,
                kind: TransferKind::Import,
                ..transfer
            },
            vec![(original.title(), body), ("Empty".into(), Body::default())],
            ""
        )
        .unwrap()
    );
    let children = &project.get(research).unwrap().children;
    assert_eq!(children[0].title, original.title());
    assert_eq!(children[0].text, "note");
    assert_eq!(children[0].rich_text, Some(rich));
    assert_eq!(children[1].title, "Empty");
    assert!(children[1].text.is_empty());
    assert!(original.path.is_file());
    assert!(other.items[1].children.is_empty());
}
