use super::*;
use scribbler::{
    rich_text::{FormatChange, RevisionLevel, RevisionSettings, RichText, TextColor},
    writing::FindDirection,
};

const FIRST: RevisionLevel = RevisionLevel::First;
const SECOND: RevisionLevel = RevisionLevel::Second;

fn apply(item: &mut Item, range: std::ops::Range<usize>, change: FormatChange) {
    assert!(
        item.rich_text
            .get_or_insert_with(RichText::default)
            .apply(&item.text, range, change)
    );
}

fn foreground(item: &Item, byte: usize) -> Option<TextColor> {
    item.rich_text.as_ref()?.format_at(byte).foreground
}

#[test]
fn revision_marking_a01_toggle_current_level() {
    let mut settings = RevisionSettings::default();
    settings.colors[0] = TextColor::rgb(21, 41, 61);
    let ordinary = TextColor::rgb(3, 24, 101);
    let mut rich = RichText::default();
    rich.apply(
        "préface",
        0.."préface".len(),
        FormatChange::Foreground(Some(ordinary)),
    );
    let mut active = None;
    RevisionLevel::toggle(&mut active, FIRST);
    rich.reconcile_typing("préface", "préface α", active, settings, None);
    RevisionLevel::toggle(&mut active, FIRST);
    rich.reconcile_typing("préface α", "préface α beta", active, settings, None);

    assert_eq!(active, None);
    assert_eq!(rich.format_at(0).foreground, Some(ordinary));
    assert_eq!(
        rich.format_at("préface".len()).foreground,
        Some(settings.color(FIRST))
    );
    assert_ne!(
        rich.format_at("préface α".len()).foreground,
        Some(settings.color(FIRST))
    );
}

#[test]
fn revision_marking_a02_mark_and_remove_selection() {
    let settings = RevisionSettings::default();
    let first = FormatChange::Foreground(Some(settings.color(FIRST)));
    let second = FormatChange::Foreground(Some(settings.color(SECOND)));
    let mut item = Item::new("Selection", Kind::Text);
    item.text = "abcdef".into();
    apply(&mut item, 2..4, first);
    apply(&mut item, 4..6, second);
    apply(&mut item, 1..2, first);
    assert_eq!(foreground(&item, 0), None);
    assert_eq!(foreground(&item, 1), Some(settings.color(FIRST)));
    let available = |item: &Item, range| {
        settings.can_remove_current(
            Some(FIRST),
            Some(&range),
            item.rich_text.as_ref().unwrap().spans(),
        )
    };
    assert!(available(&item, 2..3));
    assert!(!available(&item, 3..5));
    apply(&mut item, 2..3, settings.removal(Some(FIRST)));
    assert_eq!(foreground(&item, 2), None);
    assert_eq!(foreground(&item, 3), Some(settings.color(FIRST)));
    apply(&mut item, 3..5, settings.removal(None));
    assert_eq!(foreground(&item, 3), None);
    assert_eq!(foreground(&item, 4), None);
    assert_eq!(foreground(&item, 1), Some(settings.color(FIRST)));
    assert_eq!(foreground(&item, 5), Some(settings.color(SECOND)));
}

#[test]
fn revision_marking_a03_continuous_scope_and_palette() {
    let mut workspace = Workspace::blank();
    let mut settings = RevisionSettings::default();
    let first = settings.color(FIRST);
    let second = settings.color(SECOND);
    let ids = ["one", "two", "outside"].map(|title| {
        let mut item = Item::new(title, Kind::Text);
        item.text = "abc".into();
        let id = item.id;
        workspace.project.items[0].children.push(item);
        id
    });
    let prepare = |workspace: &mut Workspace| {
        for id in ids {
            let item = workspace.project.get_mut(id).unwrap();
            for (range, color) in [(0..1, first), (1..2, second)] {
                apply(item, range, FormatChange::Foreground(Some(color)));
            }
        }
    };
    let context = egui::Context::default();
    let command = |workspace: &mut Workspace, change| {
        let _ = context.run_ui(Default::default(), |ui| {
            workspace.remove_session_revisions(ui, ids[..2].iter().copied(), false, change);
        });
    };
    prepare(&mut workspace);
    command(&mut workspace, settings.removal(Some(FIRST)));
    for id in &ids[..2] {
        let item = workspace.project.get(*id).unwrap();
        assert_eq!(foreground(item, 0), None);
        assert_eq!(foreground(item, 1), Some(second));
    }
    assert_eq!(
        foreground(workspace.project.get(ids[2]).unwrap(), 0),
        Some(first)
    );
    for id in ids {
        workspace.project.get_mut(id).unwrap().rich_text = None;
    }
    prepare(&mut workspace);
    command(&mut workspace, settings.removal(None));
    assert!(
        workspace
            .project
            .get(ids[0])
            .unwrap()
            .rich_text
            .as_ref()
            .unwrap()
            .spans()
            .is_empty()
    );
    assert!(
        workspace
            .project
            .get(ids[1])
            .unwrap()
            .rich_text
            .as_ref()
            .unwrap()
            .spans()
            .is_empty()
    );
    assert_eq!(
        foreground(workspace.project.get(ids[2]).unwrap(), 1),
        Some(second)
    );

    let item = workspace.project.get_mut(ids[0]).unwrap();
    apply(item, 0..1, FormatChange::Foreground(Some(first)));
    settings.colors[0] = TextColor::rgb(16, 33, 64);
    apply(
        item,
        2..3,
        FormatChange::Foreground(Some(settings.color(FIRST))),
    );
    assert_eq!(
        find_view::find_revision(
            item,
            settings.color(FIRST),
            0..0,
            FindDirection::Forward,
            true
        ),
        Some(2..3)
    );
    command(&mut workspace, settings.removal(None));
    let item = workspace.project.get(ids[0]).unwrap();
    assert_eq!(foreground(item, 0), Some(first));
    assert_eq!(foreground(item, 2), None);
}

#[test]
fn revision_marking_a04_eligible_editors_and_operations() {
    let mut workspace = Workspace::blank();
    let id = workspace.selected.unwrap();
    workspace.project.revision_level = Some(FIRST);
    let settings = workspace.preferences.revisions;
    let context = egui::Context::default();
    let editor = egui::Id::new(("body", id, false));
    let draw = |workspace: &mut Workspace, events: Vec<egui::Event>, modifiers| {
        let _ = context.run_ui(
            egui::RawInput {
                events,
                modifiers,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default()
                    .show_inside(ui, |ui| workspace.edit_text_item(ui, id, false));
            },
        );
    };
    let none = egui::Modifiers::NONE;
    workspace.preferences.scratch = "scratch".into();
    workspace.project.get_mut(id).unwrap().text.clear();
    draw(&mut workspace, vec![], none);
    context.memory_mut(|memory| memory.request_focus(editor));
    draw(&mut workspace, vec![egui::Event::Text("new".into())], none);
    let item = workspace.project.get(id).unwrap();
    assert_eq!(item.text, "new");
    assert_eq!(foreground(item, 0), Some(settings.color(FIRST)));

    draw(
        &mut workspace,
        vec![egui::Event::Paste(" paste".into())],
        none,
    );
    let item = workspace.project.get(id).unwrap();
    assert_eq!(item.text, "new paste");
    assert_eq!(foreground(item, 4), Some(settings.color(FIRST)));
    let command = egui::Modifiers::COMMAND;
    draw(
        &mut workspace,
        vec![egui::Event::Key {
            key: egui::Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: command,
        }],
        command,
    );
    assert_eq!(workspace.project.get(id).unwrap().text, "new");
    let match_style = egui::Modifiers {
        mac_cmd: true,
        alt: true,
        shift: true,
        ..command
    };
    draw(
        &mut workspace,
        vec![egui::Event::Paste(" paste".into())],
        match_style,
    );
    let item = workspace.project.get(id).unwrap();
    assert_eq!(item.text, "new paste");
    assert_eq!(foreground(item, 4), Some(settings.color(FIRST)));

    let item = workspace.project.get_mut(id).unwrap();
    for change in [
        FormatChange::Strikethrough(true),
        FormatChange::Underline(true),
    ] {
        apply(item, 0..3, change);
        let color = rich_view::revision_decoration_color(change, Some(SECOND), settings).unwrap();
        item.rich_text
            .as_mut()
            .unwrap()
            .apply(&item.text, 0..3, color);
    }
    assert_eq!(foreground(item, 0), Some(settings.color(SECOND)));
    let mut rich = item.rich_text.take().unwrap();
    rich.reconcile_typing("new paste", " paste", Some(FIRST), settings, Some(0..3));
    assert!(rich.foreground_ranges(settings.color(SECOND)).is_empty());

    let draw_notes = |workspace: &mut Workspace, events: Vec<egui::Event>| {
        let _ = context.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show_inside(ui, |ui| {
                    let id = ui.make_persistent_id(("document notes", ui.ctx().viewport_id(), id));
                    ui.memory_mut(|memory| memory.request_focus(id));
                    workspace.inspector_note_links(ui, workspace.selected.unwrap());
                });
            },
        );
    };
    draw_notes(&mut workspace, vec![]);
    draw_notes(&mut workspace, vec![egui::Event::Text("notes".into())]);
    let item = workspace.project.get(id).unwrap();
    assert_eq!(
        item.note_formats()[0].format.foreground,
        Some(settings.color(FIRST))
    );
    workspace.preferences.revisions.inspector_notes = false;
    draw_notes(&mut workspace, vec![egui::Event::Text(" clear".into())]);
    let item = workspace.project.get(id).unwrap();
    assert_eq!(item.notes.as_deref(), Some("notes clear"));
    assert_eq!(item.note_formats()[0].range, 0..5);

    let draw_bookmarks = |workspace: &mut Workspace, events: Vec<egui::Event>| {
        let _ = context.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show_inside(ui, |ui| {
                    let editor = ui.make_persistent_id(("bookmark link", id));
                    ui.memory_mut(|memory| memory.request_focus(editor));
                    workspace.inspector_bookmarks(ui, Some(id));
                });
            },
        );
    };
    draw_bookmarks(&mut workspace, vec![]);
    draw_bookmarks(
        &mut workspace,
        vec![egui::Event::Text("https://example.org".into())],
    );
    let (bookmark, formats) = workspace
        .organization_view
        .inspector_link_draft(id)
        .unwrap();
    assert_eq!(bookmark, "https://example.org");
    assert_eq!(formats.format_at(0).foreground, Some(settings.color(FIRST)));

    assert_eq!(workspace.preferences.scratch, "scratch");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("revision-{}.scribbler", Uuid::new_v4()));
    workspace.project.write_new(&path).unwrap();
    let project = scribbler::project::Project::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(project.revision_level, Some(FIRST));
}

#[test]
fn revision_marking_a05_find_overstrike_and_compile_palette() {
    let mut settings = RevisionSettings::default();
    settings.colors[0] = TextColor::rgb(5, 10, 15);
    let mut workspace = Workspace::blank();
    let id = workspace.selected.unwrap();
    let item = workspace.project.get_mut(id).unwrap();
    item.text = "Alpha & Delta".into();
    apply(
        item,
        0..5,
        FormatChange::Foreground(Some(settings.color(FIRST))),
    );
    apply(item, 2..5, FormatChange::Strikethrough(true));
    apply(
        item,
        8..13,
        FormatChange::Foreground(Some(settings.color(SECOND))),
    );
    assert_eq!(
        find_view::find_revision(
            item,
            settings.color(FIRST),
            0..0,
            FindDirection::Forward,
            true
        ),
        Some(0..5)
    );
    assert_eq!(
        find_view::find_revision(
            item,
            settings.color(SECOND),
            0..5,
            FindDirection::Forward,
            false
        ),
        Some(8..13)
    );
    let mut replacement = settings;
    replacement.colors[0] = TextColor::rgb(7, 9, 11);
    assert_eq!(
        find_view::find_revision(
            item,
            replacement.color(FIRST),
            0..0,
            FindDirection::Forward,
            true
        ),
        None
    );

    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("revision-{}.fdx", Uuid::new_v4()));
    workspace.preferences.revisions = settings;
    workspace.compile_settings.format = CompileFormat::FinalDraft;
    for include in [true, false] {
        workspace.compile_settings.include_revision_colors = include;
        workspace.compile_to(&[id], &path).unwrap();
        let output = std::fs::read_to_string(&path).unwrap();
        let xml = roxmltree::Document::parse(&output).unwrap();
        let revisions: Vec<_> = xml
            .descendants()
            .filter(|node| node.has_tag_name("Revision"))
            .collect();
        let marked = xml.descendants().find(|node| {
            node.attribute("RevisionID") == Some("1")
                && node.attribute("Style") == Some("Strikeout")
        });
        assert_eq!(marked.is_some(), include);
        assert_eq!(revisions.len(), if include { 5 } else { 0 });
        if include {
            assert_eq!(revisions[0].attribute("Color"), Some("#05050A0A0F0F"));
        }
    }
    std::fs::remove_file(path).unwrap();
}
