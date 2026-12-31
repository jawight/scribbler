use eframe::egui::{
    Context, Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape,
};
use scribbler::{
    preferences::InspectorTab,
    project::Item,
    rich_text::{AnnotationKind, FormatChange, RichText},
};

use super::*;

struct Fixture {
    workspace: Workspace,
    a: Uuid,
    b: Uuid,
    c: Uuid,
    old_a: Uuid,
    new_a: Uuid,
    old_b: Uuid,
}

impl Fixture {
    fn new() -> Self {
        let mut workspace = Workspace::blank();
        let a = workspace.selected.unwrap();
        let mut b = Item::new("B", Kind::Text);
        b.text = "B historical body.".into();
        let old_b = b.snapshot("Shared");
        let old_b_id = old_b.id;
        b.text_snapshots.push(old_b);
        b.text = "B current body.".into();
        let b_id = b.id;
        let c = Item::new("C", Kind::Text);
        let c_id = c.id;
        workspace.project.items[0].children.extend([b, c]);
        let item = workspace.project.get_mut(a).unwrap();
        item.title = "A".into();
        let mut old_a = Snapshot::new("Shared", "The fox runs, then rests.".into());
        old_a.captured_at_unix = Some(100);
        let new_a = Snapshot {
            captured_at_unix: Some(200),
            ..Snapshot::new("Recent", "Second historical body.".into())
        };
        let (old_a_id, new_a_id) = (old_a.id, new_a.id);
        item.text_snapshots.extend([old_a, new_a]);
        item.text = "The fox sleeps, then rests.".into();
        workspace.secondary = Some(b_id);
        Self {
            workspace,
            a,
            b: b_id,
            c: c_id,
            old_a: old_a_id,
            new_a: new_a_id,
            old_b: old_b_id,
        }
    }

    fn open(&mut self, owner: Uuid, version: Uuid, compare: bool, secondary: bool) {
        self.workspace
            .open_inspector_copyholder_snapshot(owner, Some(version), compare, secondary);
    }

    fn target(&self, secondary: bool) -> &HistoricalSnapshot {
        let dock = self.workspace.copyholders.panes[usize::from(secondary)]
            .as_ref()
            .unwrap();
        let Target::Snapshot(target) = &dock.target else {
            panic!("Expected a snapshot target")
        };
        target
    }
}

struct UiHarness(Context);

impl UiHarness {
    fn new() -> Self {
        let ctx = Context::default();
        ctx.enable_accesskit();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        Self(ctx)
    }

    fn frame(
        &self,
        events: Vec<Event>,
        modifiers: Modifiers,
        mut draw: impl FnMut(&mut egui::Ui),
    ) -> FullOutput {
        self.0.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(940.0, 720.0))),
                modifiers,
                events,
                ..Default::default()
            },
            |ui| draw(ui),
        )
    }

    fn press(
        &self,
        label: &str,
        button: PointerButton,
        modifiers: Modifiers,
        mut draw: impl FnMut(&mut egui::Ui),
    ) -> FullOutput {
        let frame = self.frame(vec![], modifiers, &mut draw);
        let pos = crate::toolbar_icons::control_position(&frame, label)
            .or_else(|| label_rect(&frame, label).map(|rect| rect.center()))
            .unwrap_or_else(|| panic!("missing {label:?}"));
        self.frame(
            vec![
                Event::PointerMoved(pos),
                pointer(pos, button, true, modifiers),
            ],
            modifiers,
            &mut draw,
        );
        self.frame(
            vec![pointer(pos, button, false, modifiers)],
            modifiers,
            &mut draw,
        );
        self.frame(vec![], modifiers, draw)
    }
}

fn pointer(pos: Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers,
    }
}

fn label_rect(frame: &FullOutput, label: &str) -> Option<Rect> {
    frame.shapes.iter().find_map(|shape| match &shape.shape {
        Shape::Text(text) if text.galley.text() == label => Some(text.visual_bounding_rect()),
        _ => None,
    })
}

#[test]
fn cst_t01_document_menus_keep_panes_separate_and_show_empty_state() {
    let mut f = Fixture::new();
    let ui = UiHarness::new();
    f.workspace.copyholders.load(false, f.c, true, false);
    let primary_instance = f.workspace.copyholders.panes[0].as_ref().unwrap().instance;
    for (side, label, owner, version) in [
        (false, "A · Shared", f.a, f.old_a),
        (true, "B · Shared", f.b, f.old_b),
        (false, "A · Recent", f.a, f.new_a),
    ] {
        f.workspace.active_secondary = side;
        let mut show = |ui: &mut egui::Ui| {
            f.workspace.toolbar(ui);
        };
        for command in ["Writing Tools", "View Snapshot on Copyholder", label] {
            ui.press(command, PointerButton::Primary, Modifiers::NONE, &mut show);
        }
        assert_eq!(f.target(side).owner, owner);
        assert_eq!(f.target(side).saved.id, version);
    }
    assert_eq!(f.target(true).saved.id, f.old_b);
    assert_eq!(f.workspace.selected, Some(f.a));
    assert_eq!(f.workspace.secondary, Some(f.b));
    assert_eq!(
        f.workspace.copyholders.panes[0].as_ref().unwrap().instance,
        primary_instance
    );
    assert_eq!(
        f.workspace.copyholders.panes[1].as_ref().unwrap().placement,
        Placement::Below
    );

    f.workspace.open_in_pane(Some(f.c), false);
    f.workspace.active_secondary = false;
    let mut show = |ui: &mut egui::Ui| {
        f.workspace.toolbar(ui);
    };
    ui.press(
        "Writing Tools",
        PointerButton::Primary,
        Modifiers::NONE,
        &mut show,
    );
    let menu = ui.press(
        "View Snapshot on Copyholder",
        PointerButton::Primary,
        Modifiers::NONE,
        &mut show,
    );
    assert!(label_rect(&menu, "No Snapshots").is_some());
    ui.press(
        "No Snapshots",
        PointerButton::Primary,
        Modifiers::NONE,
        show,
    );
    assert_eq!(f.target(false).saved.id, f.new_a);
}

#[test]
fn cst_t02_inspector_resolves_displayed_rows_and_routes_option_drop() {
    let mut f = Fixture::new();
    let ui = UiHarness::new();
    f.workspace.inspector_tab = InspectorTab::Snapshots;
    f.workspace.inspector_pane = Some(false);
    let mut show = |ui: &mut egui::Ui| f.workspace.details(ui);
    ui.press("Recent", PointerButton::Primary, Modifiers::NONE, &mut show);
    ui.press(
        "Shared",
        PointerButton::Secondary,
        Modifiers::NONE,
        &mut show,
    );
    ui.press(
        "View on Copyholder",
        PointerButton::Primary,
        Modifiers::NONE,
        &mut show,
    );
    assert_eq!(f.target(false).saved.id, f.old_a);
    let mut show = |ui: &mut egui::Ui| f.workspace.details(ui);
    ui.press(
        "Newest First",
        PointerButton::Primary,
        Modifiers::NONE,
        &mut show,
    );
    ui.press(
        "Oldest First",
        PointerButton::Primary,
        Modifiers::NONE,
        &mut show,
    );
    ui.press(
        "Shared",
        PointerButton::Primary,
        Modifiers::COMMAND,
        &mut show,
    );
    ui.press(
        "Copyholder",
        PointerButton::Primary,
        Modifiers::NONE,
        &mut show,
    );
    ui.press(
        "View Changes on Copyholder",
        PointerButton::Primary,
        Modifiers::NONE,
        &mut show,
    );
    assert_eq!(f.target(false).saved.id, f.old_a);
    assert!(f.target(false).compare);
    f.workspace
        .open_inspector_copyholder_snapshot(f.a, None, false, false);
    assert!(f.target(false).compare);

    let mut show = |ui: &mut egui::Ui| f.workspace.details(ui);
    let frame = ui.frame(vec![], Modifiers::NONE, &mut show);
    let grab = label_rect(&frame, "Recent").unwrap().center();
    let dragged = grab + egui::vec2(140.0, 80.0);
    ui.frame(
        vec![
            Event::PointerMoved(grab),
            pointer(grab, PointerButton::Primary, true, Modifiers::NONE),
        ],
        Modifiers::NONE,
        &mut show,
    );
    ui.frame(
        vec![Event::PointerMoved(dragged)],
        Modifiers::NONE,
        &mut show,
    );
    let selection = egui::DragAndDrop::payload::<SnapshotDrag>(&ui.0).unwrap();
    assert_eq!(selection.owner, f.a);
    assert_eq!(selection.version, f.old_a);
    ui.frame(
        vec![pointer(
            dragged,
            PointerButton::Primary,
            false,
            Modifiers::NONE,
        )],
        Modifiers::NONE,
        show,
    );

    f.workspace.copyholders.load(true, f.c, true, false);
    for (project, version, modifiers, expected) in [
        (
            f.workspace.project.id,
            f.old_a,
            Modifiers::NONE,
            (f.old_a, false),
        ),
        (
            f.workspace.project.id,
            f.new_a,
            Modifiers::ALT,
            (f.new_a, true),
        ),
        (Uuid::new_v4(), f.old_a, Modifiers::NONE, (f.new_a, true)),
    ] {
        let mut show = |ui: &mut egui::Ui| f.workspace.draw_copyholder(ui, true);
        let frame = ui.frame(vec![], modifiers, &mut show);
        let pos = label_rect(&frame, "Copyholder").unwrap().center();
        ui.frame(
            vec![
                Event::PointerMoved(pos),
                pointer(pos, PointerButton::Primary, true, modifiers),
            ],
            modifiers,
            &mut show,
        );
        egui::DragAndDrop::set_payload(
            &ui.0,
            SnapshotDrag {
                project,
                owner: f.a,
                version,
            },
        );
        ui.frame(
            vec![pointer(pos, PointerButton::Primary, false, modifiers)],
            modifiers,
            &mut show,
        );
        assert_eq!((f.target(true).saved.id, f.target(true).compare), expected);
    }
    let body = ui.frame(vec![], Modifiers::NONE, |ui| {
        f.workspace.draw_copyholder(ui, true)
    });
    assert!(label_rect(&body, "Previous Change").is_some());
    assert!(body.shapes.iter().any(
        |shape| matches!(&shape.shape, Shape::Text(text) if text.galley.text().contains("sleeps"))
    ));
    assert_eq!(f.workspace.secondary, Some(f.b));

    let main_header = Pos2::new(515.0, 12.0);
    let project = f.workspace.project.id;
    let mut show = |ui: &mut egui::Ui| {
        f.workspace.pane_navigation(ui, true);
    };
    ui.frame(
        vec![
            Event::PointerMoved(main_header),
            pointer(main_header, PointerButton::Primary, true, Modifiers::NONE),
        ],
        Modifiers::NONE,
        &mut show,
    );
    egui::DragAndDrop::set_payload(
        &ui.0,
        SnapshotDrag {
            project,
            owner: f.a,
            version: f.old_a,
        },
    );
    ui.frame(
        vec![pointer(
            main_header,
            PointerButton::Primary,
            false,
            Modifiers::NONE,
        )],
        Modifiers::NONE,
        show,
    );
    assert_eq!(
        f.workspace.copyholders.editor_snapshots[1]
            .as_ref()
            .unwrap()
            .0
            .saved
            .id,
        f.old_a
    );
    assert_eq!(f.target(true).saved.id, f.new_a);

    f.workspace.active_secondary = false;
    let mut show = |ui: &mut egui::Ui| {
        f.workspace.toolbar(ui);
    };
    for command in ["Writing Tools", "View Snapshot on Copyholder", "A · Shared"] {
        ui.press(command, PointerButton::Primary, Modifiers::ALT, &mut show);
    }
    assert_eq!(f.target(false).saved.id, f.old_a);
    assert!(f.target(false).compare);
}

#[test]
fn cst_t03_snapshot_text_is_selectable_read_only_and_compares_using_project_levels() {
    let mut f = Fixture::new();
    let ui = UiHarness::new();
    let historic = "The fox runs, then rests.";
    let mut rich = RichText::default();
    rich.apply(historic, 0..7, FormatChange::Bold(true));
    rich.add_annotation(historic, 0..3, AnnotationKind::Comment, "Historic comment")
        .unwrap();
    rich.add_annotation(
        historic,
        4..7,
        AnnotationKind::Footnote,
        "Historic footnote",
    )
    .unwrap();
    let original = &mut f.workspace.project.get_mut(f.a).unwrap().text_snapshots[0];
    original.rich_text = Some(rich);
    let before = f.workspace.project.get(f.a).unwrap().clone();
    f.open(f.a, f.old_a, false, true);
    let mut show = |ui: &mut egui::Ui| f.workspace.draw_copyholder(ui, true);
    let frame = ui.frame(vec![], Modifiers::NONE, &mut show);
    let galley = frame
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            Shape::Text(text) if text.galley.text() == historic => Some(text),
            _ => None,
        })
        .unwrap();
    assert!(galley.galley.job.sections.len() > 1);
    let rect = galley.visual_bounding_rect();
    let from = Pos2::new(rect.left() + 0.1, rect.center().y);
    let to = Pos2::new(rect.right() + 1.0, rect.center().y);
    ui.frame(
        vec![
            Event::PointerMoved(from),
            pointer(from, PointerButton::Primary, true, Modifiers::NONE),
        ],
        Modifiers::NONE,
        &mut show,
    );
    ui.frame(vec![Event::PointerMoved(to)], Modifiers::NONE, &mut show);
    ui.frame(
        vec![pointer(to, PointerButton::Primary, false, Modifiers::NONE)],
        Modifiers::NONE,
        &mut show,
    );
    let copy = ui.frame(
        vec![
            Event::Copy,
            Event::Text("typed".into()),
            Event::Paste("pasted".into()),
        ],
        Modifiers::NONE,
        &mut show,
    );
    assert!(
        copy.platform_output.commands.iter().any(
            |command| matches!(command, egui::OutputCommand::CopyText(text) if text == historic)
        )
    );
    ui.press(
        "Annotations",
        PointerButton::Primary,
        Modifiers::NONE,
        &mut show,
    );
    let notes = ui.press(
        "Comment · The",
        PointerButton::Primary,
        Modifiers::NONE,
        &mut show,
    );
    assert!(label_rect(&notes, "Historic comment").is_some());
    let notes = ui.press(
        "Footnote · fox",
        PointerButton::Primary,
        Modifiers::NONE,
        &mut show,
    );
    assert!(label_rect(&notes, "Historic footnote").is_some());

    f.open(f.a, f.old_a, true, true);
    let markings = |frame: &FullOutput| {
        frame
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.text().contains("runs") => {
                    Some(text.galley.job.as_ref())
                }
                _ => None,
            })
            .flat_map(|job| {
                job.sections
                    .iter()
                    .filter(|section| section.format.strikethrough.width > 0.0)
                    .map(|section| job.text[section.byte_range.clone()].to_string())
            })
            .collect::<Vec<_>>()
    };
    let word = ui.frame(vec![], Modifiers::NONE, |ui| {
        f.workspace.draw_copyholder(ui, true)
    });
    assert!(markings(&word).iter().any(|marked| marked == "runs"));
    f.workspace.project.snapshot_comparison_levels = Some([true, false, false]);
    let paragraph = ui.frame(vec![], Modifiers::NONE, |ui| {
        f.workspace.draw_copyholder(ui, true)
    });
    assert!(
        markings(&paragraph)
            .iter()
            .any(|marked| marked.contains(historic))
    );
    let compare = ui.press(
        "Next Change",
        PointerButton::Primary,
        Modifiers::NONE,
        |ui| f.workspace.draw_copyholder(ui, true),
    );
    assert!(label_rect(&compare, "Previous Change").is_some());
    f.workspace.open_in_pane(Some(f.c), true);
    f.workspace.step_pane_history(true, false);
    assert_eq!(f.workspace.secondary, Some(f.b));
    assert_eq!(f.target(true).saved.id, f.old_a);
    let after = f.workspace.project.get(f.a).unwrap();
    assert_eq!(after.text, before.text);
    assert_eq!(after.text_snapshots, before.text_snapshots);
}

#[test]
fn cst_t04_reopening_restores_modes_layout_and_replacement_but_not_explicit_close() {
    let mut f = Fixture::new();
    let path = std::env::temp_dir().join(format!("scribbler-snapshot-test-{}", Uuid::new_v4()));
    std::fs::create_dir(&path).unwrap();
    let project = path.join("Snapshot.scbr");
    f.workspace.project.write(&project).unwrap();
    f.workspace.path = Some(project.clone());
    f.workspace.preferences_path = Some(path.join("Preferences.json"));
    f.workspace.preferences.reopen_reference_panels = false;
    f.open(f.a, f.old_a, false, false);
    f.open(f.b, f.old_b, true, true);
    for (index, placement, points) in [(0, Placement::Above, 156), (1, Placement::Below, 240)] {
        let pane = f.workspace.copyholders.panes[index].as_mut().unwrap();
        pane.place(placement);
        pane.divider = Some((placement, points));
        f.workspace.copyholders.preferred[index] = Some(placement);
    }
    let before = f.workspace.copyholder_session().unwrap().1.session;
    f.workspace
        .request(crate::Action::CloseProject, &Context::default());
    f.workspace.open_project_at(project.clone());
    assert_eq!(f.workspace.copyholder_session().unwrap().1.session, before);
    assert!(!f.target(false).compare);
    assert!(f.target(true).compare);

    f.workspace.copyholders.load(false, f.c, true, false);
    f.workspace.copyholders.close(1);
    assert!(!f.workspace.copyholders.reopen(&f.workspace.project, 1));
    f.workspace
        .request(crate::Action::CloseProject, &Context::default());
    f.workspace.open_project_at(project);
    assert_eq!(
        f.workspace.copyholders.panes[0].as_ref().unwrap().item(),
        Some(f.c)
    );
    assert!(f.workspace.copyholders.panes[1].is_none());
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn cst_t05_cached_history_survives_deletion_and_uncached_history_handles_missing_data() {
    let mut f = Fixture::new();
    f.open(f.a, f.old_a, false, true);
    let ui = UiHarness::new();
    let historic = f.target(true).saved.text.clone();
    let cached = f
        .workspace
        .copyholders
        .session(&f.workspace.project, Some(f.b), false);
    let mut uncached = cached.clone();
    uncached.snapshots[1].as_mut().unwrap().cached = None;
    f.workspace
        .project
        .get_mut(f.a)
        .unwrap()
        .text_snapshots
        .retain(|saved| saved.id != f.old_a);
    let draw = |fixture: &mut Fixture| {
        ui.frame(vec![], Modifiers::NONE, |ui| {
            fixture.workspace.draw_copyholder(ui, true)
        })
    };
    assert!(label_rect(&draw(&mut f), &historic).is_some());
    f.workspace
        .copyholders
        .restore(&f.workspace.project, uncached.clone());
    assert!(f.target(true).saved.text.is_empty());
    f.workspace
        .copyholders
        .restore(&f.workspace.project, cached.clone());
    assert_eq!(f.target(true).saved.text, historic);
    f.open(f.a, f.new_a, false, true);
    assert!(label_rect(&draw(&mut f), "Second historical body.").is_some());

    f.workspace
        .copyholders
        .restore(&f.workspace.project, cached.clone());
    assert!(f.workspace.project.trash(&[f.a]));
    assert!(f.workspace.project.purge_trash_items(&[f.a]));
    assert!(label_rect(&draw(&mut f), &historic).is_some());
    f.workspace
        .copyholders
        .restore(&f.workspace.project, uncached);
    assert!(f.workspace.copyholders.panes[1].is_none());
    f.workspace
        .copyholders
        .restore(&f.workspace.project, cached.clone());
    assert_eq!(f.target(true).saved.text, historic);
    assert_eq!(
        f.workspace.project.get(f.b).unwrap().text,
        "B current body."
    );

    let mut corrupt = serde_json::to_value(cached).unwrap();
    corrupt["snapshots"][0] = serde_json::json!({"owner":f.a});
    let decoded: CopyholderSession = serde_json::from_value(corrupt).unwrap();
    assert!(decoded.snapshots[0].is_none());
    assert!(decoded.snapshots[1].is_some());
}
