use std::{fs, path::PathBuf};

use egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, vec2};
use scribbler::planning::{PlanColor, Plotline, Unit};

use super::*;
use crate::CompileFormat;
use crate::planning_view::Dialog;

struct Fixture {
    workspace: Workspace,
    files: PathBuf,
    scenes: [Uuid; 5],
    debt: Uuid,
    manuscript: Uuid,
}

impl Fixture {
    fn new() -> Self {
        let files = std::env::temp_dir().join(format!("scribbler-outline-{}", Uuid::new_v4()));
        fs::create_dir(&files).unwrap();
        let mut workspace = Workspace::blank();
        let draft = &mut workspace.project.items[0].children;
        draft[0].text = "Separate manuscript text.".into();
        draft[0].title = "Spark".into();
        draft[0].synopsis = Some("The lantern relay is cold.".into());
        let manuscript = draft[0].id;
        let glass_document = workspace
            .project
            .create_timeline_document("Glass".into(), "Penn sights through a cracked lens.".into());
        let mut timeline = Timeline::new();
        timeline.units.push(Unit::default());
        timeline.plotlines[0].title = "Beacon".into();
        let debt = Uuid::new_v4();
        timeline.plotlines.push(Plotline {
            id: debt,
            title: "Debt".into(),
            color: PlanColor::Moss,
        });
        let beacon = timeline.plotlines[0].id;
        let first = timeline.units[0].id;
        let second = timeline.units[1].id;
        let scenes = [
            ("Spark", "The lantern relay is cold.", first, beacon),
            ("Ash", "Mira pockets the fuse.", first, beacon),
            (
                "Glass",
                "Penn sights through a cracked lens.",
                first,
                beacon,
            ),
            ("Bill", "The quay collector arrives.", first, debt),
            ("Dawn", "Harbor lights blink in unison.", second, beacon),
        ]
        .map(|(title, body, unit, line)| {
            let mut scene = Scene::new(unit, line);
            scene.title = title.into();
            scene.description = body.into();
            scene.manuscript = match title {
                "Spark" => Some(manuscript),
                "Glass" => Some(glass_document),
                _ => None,
            };
            let id = scene.id;
            timeline.scenes.push(scene);
            id
        });
        workspace.commit_timeline(Some(timeline));
        workspace.planning_view.open = true;
        workspace.planning_view.page = Page::Outline;
        Self {
            workspace,
            files,
            scenes,
            debt,
            manuscript,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.files);
    }
}

#[test]
fn generated_order_interleaves_stacks_and_keeps_each_linked_scene() {
    let fixture = Fixture::new();
    let timeline = fixture.workspace.project.timeline.as_ref().unwrap();
    let ids: Vec<_> = sections(timeline, None)
        .flat_map(|(_, entries)| entries.into_iter().map(|(scene, _)| scene.id))
        .collect();
    let [spark, ash, glass, bill, dawn] = fixture.scenes;
    assert_eq!(ids, [spark, bill, ash, glass, dawn]);
    let ids: Vec<_> = sections(timeline, Some(fixture.debt))
        .flat_map(|(_, entries)| entries.into_iter().map(|(scene, _)| scene.id))
        .collect();
    assert_eq!(ids, [bill]);
}

#[test]
fn outline_edit_reaches_one_duplicate_title_and_navigation_uses_scene_identity() {
    let mut fixture = Fixture::new();
    let workspace = &mut fixture.workspace;
    let [spark, _, _, bill, _] = fixture.scenes;
    let timeline = workspace.project.timeline.as_mut().unwrap();
    timeline
        .scenes
        .iter_mut()
        .find(|s| s.id == bill)
        .unwrap()
        .title = "Spark".into();
    workspace.planning_view.outline_plotline = Some(fixture.debt);
    let ctx = egui::Context::default();
    ctx.global_style_mut(|style| style.animation_time = 0.0);
    let run = |workspace: &mut Workspace, events| {
        ctx.run_ui(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960.0, 720.0))),
                ..Default::default()
            },
            |ui| workspace.draw_story_plan(ui),
        )
    };
    let click = |workspace: &mut Workspace, output: &FullOutput, title: &str| {
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.text() == title => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing control {title}"));
        let button = |pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        let _ = run(workspace, vec![Event::PointerMoved(pos), button(true)]);
        let _ = run(workspace, vec![button(false)]);
    };

    let _ = run(workspace, vec![]);
    let output = run(workspace, vec![]);
    click(workspace, &output, "Edit Scene");
    let Some(Dialog::Scene(draft)) = workspace.planning_view.dialog.as_mut() else {
        panic!("Outline edit did not open scene editor");
    };
    assert_eq!(draft.id, bill);
    draft.title = "Ledger".into();
    draft.description = "A second namesake keeps his own description.".into();
    let output = run(workspace, vec![]);
    click(workspace, &output, "Save Scene");
    let timeline = workspace.project.timeline.as_ref().unwrap();
    assert_eq!(timeline.scene(spark).unwrap().title, "Spark");
    assert_eq!(timeline.scene(bill).unwrap().title, "Ledger");
    assert!(
        render(&workspace.project, timeline, None)
            .contains("A second namesake keeps his own description.")
    );
    assert_eq!(
        workspace.project.get(fixture.manuscript).unwrap().text,
        "Separate manuscript text."
    );

    let output = run(workspace, vec![]);
    click(workspace, &output, "Ledger");
    assert!(workspace.planning_view.page == Page::Timeline);
    assert_eq!(workspace.planning_view.selected, Some(bill));

    workspace.planning_view.page = Page::Outline;
    workspace.planning_view.outline_plotline = None;
    let _ = run(workspace, vec![]);
    let output = run(workspace, vec![]);
    click(workspace, &output, "Open Document");
    assert!(!workspace.planning_view.open);
    assert_eq!(workspace.selected, Some(fixture.manuscript));
}

#[test]
fn export_matches_outline_and_cancellation_preserves_output_and_compile() {
    let mut fixture = Fixture::new();
    let workspace = &mut fixture.workspace;
    workspace.compile_settings.format = CompileFormat::PlainText;
    let selected = workspace.default_compile_selection();
    let before = fixture.files.join("Before.txt");
    workspace.compile_to(&selected, &before).unwrap();
    let destination = fixture.files.join("Salt Relay Outline.txt");
    assert!(workspace.finish_story_outline(Some(destination.clone()), |_| panic!()));
    let expected = concat!(
        "Chapter 1\n\n",
        "Spark (Beacon)\nThe lantern relay is cold.\n\n",
        "Bill (Debt)\nThe quay collector arrives.\n\n",
        "Ash (Beacon)\nMira pockets the fuse.\n\n",
        "Glass (Beacon)\nPenn sights through a cracked lens.\n\n",
        "Chapter 2\n\n",
        "Dawn (Beacon)\nHarbor lights blink in unison.\n\n",
    );
    assert_eq!(fs::read_to_string(&destination).unwrap(), expected);

    workspace.planning_view.outline_plotline = Some(fixture.debt);
    assert!(!workspace.finish_story_outline(None, |_| panic!()));
    assert!(
        !workspace.finish_story_outline(Some(destination.with_extension("md")), |path| {
            assert_eq!(path, destination);
            false
        })
    );
    assert_eq!(fs::read_to_string(&destination).unwrap(), expected);
    assert!(workspace.finish_story_outline(Some(destination.clone()), |_| panic!()));
    assert_eq!(
        fs::read_to_string(&destination).unwrap(),
        "Chapter 1\n\nBill (Debt)\nThe quay collector arrives.\n\nChapter 2\n\n"
    );
    let after = fixture.files.join("After.txt");
    assert_eq!(workspace.default_compile_selection(), selected);
    workspace.compile_to(&selected, &after).unwrap();
    assert_eq!(fs::read(before).unwrap(), fs::read(after).unwrap());
}
