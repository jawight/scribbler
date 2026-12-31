use super::*;
use crate::{CompileFormat, SaveMode};
use scribbler::backup::{Compression, backup_to_path};
use std::{fs, path::PathBuf};

struct Fixture {
    timeline: Timeline,
    units: [Uuid; 2],
    lines: [Uuid; 2],
    scenes: [Uuid; 5],
}

impl Fixture {
    fn new() -> Self {
        let mut timeline = Timeline::new();
        timeline.units.push(Unit::default());
        timeline.plotlines[0].title = "Beacon".into();
        timeline.plotlines.push(Plotline {
            id: Uuid::new_v4(),
            title: "Debt".into(),
            color: PlanColor::Moss,
        });
        let units = [timeline.units[0].id, timeline.units[1].id];
        let lines = [timeline.plotlines[0].id, timeline.plotlines[1].id];
        let scenes = [
            ("Spark", units[0], lines[0]),
            ("Ash", units[0], lines[0]),
            ("Glass", units[0], lines[0]),
            ("Bill", units[0], lines[1]),
            ("Dawn", units[1], lines[0]),
        ]
        .map(|(title, unit, line)| {
            let mut scene = Scene::new(unit, line);
            scene.title = title.into();
            let id = scene.id;
            timeline.scenes.push(scene);
            id
        });
        Self {
            timeline,
            units,
            lines,
            scenes,
        }
    }
}

#[test]
fn timeline_history_controls_live_in_the_edit_menu() {
    use crate::toolbar_icons::control_position;

    let mut workspace = Workspace::blank();
    workspace.startup = false;
    workspace.planning_view.show_planning_page(Page::Timeline);
    workspace.commit_timeline(Some(Timeline::new()));
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let frame = |workspace: &mut Workspace, events, edit_menu| {
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                if edit_menu {
                    workspace.plan_history_menu(ui);
                } else {
                    workspace.draw_story_plan(ui);
                }
            },
        )
    };
    let output = frame(&mut workspace, vec![], false);
    for label in [PLAN_UNDO_LABEL, PLAN_REDO_LABEL] {
        assert!(control_position(&output, label).is_none(), "{label}");
    }
    for label in ["Timeline Structure…", "Plotlines Across", "Filters"] {
        assert!(control_position(&output, label).is_some(), "{label}");
    }
    assert_eq!(workspace.plan_history_menu_state(), Some([true, false]));

    let output = frame(&mut workspace, vec![], true);
    let pos = control_position(&output, PLAN_UNDO_LABEL).unwrap();
    let pointer = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        modifiers: Modifiers::NONE,
        pressed,
    };
    frame(
        &mut workspace,
        vec![egui::Event::PointerMoved(pos), pointer(true)],
        true,
    );
    frame(&mut workspace, vec![pointer(false)], true);
    assert!(workspace.project.timeline.is_none());
    assert_eq!(workspace.plan_history_menu_state(), Some([false, true]));

    workspace.planning_view.show_planning_page(Page::Templates);
    assert_eq!(workspace.plan_history_menu_state(), None);
    let output = frame(&mut workspace, vec![], false);
    for label in [PLAN_UNDO_LABEL, PLAN_REDO_LABEL, "Filters"] {
        assert!(control_position(&output, label).is_none(), "{label}");
    }
}

#[test]
fn renamed_reordered_headings_and_plotlines_carry_cards_and_undo() {
    let Fixture {
        timeline,
        units,
        scenes,
        ..
    } = Fixture::new();
    let mut workspace = Workspace::blank();
    workspace.commit_timeline(Some(timeline.clone()));
    let mut changed = timeline.clone();
    changed.unit_label = "Episode".into();
    assert_eq!(changed.unit_title(0), "Episode 1");
    changed.unit_label = "Beat".into();
    changed.units[1].title = "Floodgate".into();
    changed.units.swap(0, 1);
    assert_eq!(changed.unit_title(0), "Floodgate");
    assert_eq!(changed.unit_title(1), "Beat 2");
    workspace.commit_timeline(Some(changed.clone()));
    let mut reordered = changed.clone();
    reordered.plotlines.swap(0, 1);
    assert_eq!(
        reordered
            .ordered_scenes(units[0])
            .map(|scene| scene.id)
            .collect::<Vec<_>>(),
        [scenes[3], scenes[0], scenes[1], scenes[2]]
    );
    workspace.commit_timeline(Some(reordered));
    workspace.replay_timeline(false);
    assert_eq!(workspace.project.timeline, Some(changed));
    workspace.replay_timeline(false);
    assert_eq!(workspace.project.timeline, Some(timeline));
    assert!(workspace.dirty());
}

#[test]
fn drag_and_keyboard_share_one_move_with_stack_order_and_invalid_target_safety() {
    let Fixture {
        mut timeline,
        units: [first, next],
        lines: [beacon, debt],
        scenes: [spark, ash, glass, bill, dawn],
    } = Fixture::new();
    assert!(timeline.move_scene(spark, first, beacon, DropPosition::After(glass)));
    assert_eq!(
        timeline
            .stack(first, beacon)
            .map(|scene| scene.id)
            .collect::<Vec<_>>(),
        [ash, glass, spark]
    );
    assert!(timeline.move_scene(glass, next, beacon, DropPosition::After(dawn)));
    assert!(timeline.move_scene(glass, first, debt, DropPosition::Before(bill)));
    let before = timeline.clone();
    assert!(
        Movement::Stack(-1)
            .destination(&timeline, timeline.scene(glass).unwrap())
            .is_none()
    );
    assert!(!timeline.move_scene(glass, next, beacon, DropPosition::After(bill)));
    assert_eq!(timeline, before);

    for movement in [Movement::Stack(1), Movement::Line(-1), Movement::Unit(1)] {
        let (id, unit, line, position) = movement
            .destination(&timeline, timeline.scene(glass).unwrap())
            .unwrap();
        assert!(timeline.move_scene(id, unit, line, position));
    }
    assert_eq!(
        timeline
            .stack(next, beacon)
            .map(|scene| scene.id)
            .collect::<Vec<_>>(),
        [dawn, glass]
    );
    assert_eq!(timeline.scenes.len(), 5);
    assert!(timeline.validate().is_ok());
}

#[test]
fn color_and_attributes_filter_by_union_and_survive_delete_undo_and_reopen() {
    let Fixture {
        mut timeline,
        scenes: [_, ash, _, bill, _],
        ..
    } = Fixture::new();
    let tide = Uuid::new_v4();
    let risk = Uuid::new_v4();
    timeline.fields = vec![
        SceneField {
            id: tide,
            name: "Tide".into(),
            paragraph: false,
        },
        SceneField {
            id: risk,
            name: "Risk".into(),
            paragraph: true,
        },
    ];
    let high_tide = timeline
        .scenes
        .iter_mut()
        .find(|scene| scene.id == ash)
        .unwrap();
    high_tide.attributes.insert(tide, "High".into());
    high_tide
        .attributes
        .insert(risk, "Rope frays.\nCrew keeps rowing.".into());
    timeline
        .scenes
        .iter_mut()
        .find(|scene| scene.id == bill)
        .unwrap()
        .color = Some(PlanColor::Ochre);
    let matching = |filters: &Filters| {
        timeline
            .scenes
            .iter()
            .filter(|scene| {
                filters.matches(
                    scene,
                    timeline
                        .plotlines
                        .iter()
                        .find(|line| line.id == scene.plotline)
                        .unwrap(),
                )
            })
            .map(|scene| scene.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        matching(&Filters {
            colors: vec![PlanColor::Ochre],
            attributes: vec![(tide, "High".into())],
            records: vec![],
        }),
        [ash, bill]
    );
    assert_eq!(
        matching(&Filters {
            colors: vec![],
            attributes: vec![(tide, String::new())],
            records: vec![],
        })
        .len(),
        4
    );

    let mut workspace = Workspace::blank();
    workspace.commit_timeline(Some(timeline.clone()));
    let mut deleted = timeline.clone();
    deleted.scenes.retain(|scene| scene.id != ash);
    workspace.commit_timeline(Some(deleted));
    workspace.replay_timeline(false);

    let files = TestFiles::new();
    let path = files.0.join("Salt Relay.scbr");
    assert!(workspace.save_project_at(path.clone(), false, false));
    assert_eq!(Project::read(path).unwrap().timeline, Some(timeline));
}

#[test]
fn moving_linked_planning_cards_preserves_binder_order_and_compile_after_save_and_backup() {
    let files = TestFiles::new();
    let mut workspace = Workspace::blank();
    let children = &mut workspace.project.items[0].children;
    let a = children[0].id;
    children[0].text = "Alpha lantern".into();
    let mut second = Item::new("Second", Kind::Text);
    second.text = "Bravo tide".into();
    let b = second.id;
    children.push(second);
    workspace.compile_settings.format = CompileFormat::PlainText;
    let selection = workspace.default_compile_selection();
    assert_eq!(selection, [a, b]);
    let before = files.0.join("Before.txt");
    workspace.compile_to(&selection, &before).unwrap();
    let Fixture {
        timeline,
        units,
        lines,
        scenes,
    } = Fixture::new();
    workspace.commit_timeline(Some(timeline));
    let mut owned = Scene::new(units[0], lines[0]);
    owned.title = "Across the breakwater".into();
    let owned_scene = owned.id;
    workspace.save_planned_scene(owned);
    let owned_document = workspace
        .project
        .timeline
        .as_ref()
        .unwrap()
        .scene(owned_scene)
        .unwrap()
        .manuscript
        .unwrap();
    workspace.project.get_mut(owned_document).unwrap().text = "Planning prose".into();
    assert!(workspace.link_binder_scene(TimelineScope::Main, units[1], lines[0], b));
    let mut timeline = workspace.project.timeline.clone().unwrap();
    let shortcut = timeline.scenes.last().unwrap().id;
    assert!(timeline.move_scene(
        shortcut,
        units[0],
        lines[0],
        DropPosition::Before(scenes[0])
    ));
    workspace.commit_timeline(Some(timeline.clone()));
    let after = files.0.join("After.txt");
    assert_eq!(workspace.default_compile_selection(), selection);
    workspace.compile_to(&selection, &after).unwrap();
    assert_eq!(fs::read(&before).unwrap(), fs::read(&after).unwrap());

    workspace.project.get_mut(b).unwrap().title = "Renamed manuscript".into();
    workspace
        .project
        .get_mut(b)
        .unwrap()
        .text
        .push_str(". The watch has changed.");
    assert_eq!(
        manuscript(&workspace.project, b).unwrap().title,
        "Renamed manuscript"
    );
    workspace.edited();
    let path = files.0.join("Salt Relay.scbr");
    assert!(workspace.save_project_at(path.clone(), false, false));
    let backup = files.0.join("Backup.scbr");
    backup_to_path(&path, &backup, Compression::None).unwrap();
    for source in [path, backup] {
        let mut reopened = Workspace::blank();
        reopened.project = Project::read(source).unwrap();
        assert_eq!(reopened.project.timeline.as_ref(), Some(&timeline));
        assert!(reopened.project.owns_timeline_document(owned_document));
        assert_eq!(
            reopened.project.get(owned_document).unwrap().text,
            "Planning prose"
        );
        assert_eq!(reopened.default_compile_selection(), [a, b]);
        let outline = files.0.join("Outline.txt");
        assert!(reopened.finish_story_outline(Some(outline.clone()), |_| true));
        let outline = fs::read_to_string(outline).unwrap();
        assert!(
            outline.find("Renamed manuscript").unwrap()
                < outline.find("Across the breakwater").unwrap()
        );
        reopened.compile_settings.format = CompileFormat::PlainText;
        let edited = files.0.join("Edited.txt");
        reopened.compile_to(&selection, &edited).unwrap();
        assert_eq!(
            fs::read_to_string(edited).unwrap(),
            "Alpha lantern\n\nBravo tide. The watch has changed."
        );
    }
}

#[test]
fn canceled_save_and_failed_write_keep_planning_and_prose_available_for_retry() {
    let files = TestFiles::new();
    let mut workspace = Workspace::blank();
    workspace.commit_timeline(Some(Timeline::new()));
    assert!(!workspace.save_project_with_destination(false, SaveMode::Automatic, |_| None));
    assert!(workspace.dirty());
    let path = files.0.join("Salt Relay.scbr");
    assert!(workspace.save_project_at(path.clone(), false, false));
    let original = Project::read(&path).unwrap();
    let mut changed = workspace.project.timeline.clone().unwrap();
    changed.unit_label = "Episode".into();
    workspace.commit_timeline(Some(changed.clone()));
    workspace.project.items[0].children[0].text = "Revised prose".into();
    let missing_directory = files.0.join("Missing").join("Salt Relay.scbr");
    assert!(!workspace.save_project_at(missing_directory, false, false));
    assert_eq!(Project::read(&path).unwrap(), original);
    assert!(workspace.dirty());
    assert_eq!(workspace.project.timeline, Some(changed));
    workspace.problem = None;
    assert!(workspace.save_project_at(path.clone(), false, false));
    assert!(!workspace.dirty());
    assert_eq!(Project::read(path).unwrap(), workspace.project);
}

struct TestFiles(PathBuf);

impl TestFiles {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("scribbler-planning-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestFiles {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn focused_card_can_move_by_keyboard_and_drag_into_a_stack() {
    use egui::{Event, FullOutput, PointerButton, Pos2, RawInput, Rect, Shape, pos2};

    let Fixture {
        timeline,
        units,
        lines,
        scenes,
    } = Fixture::new();
    let mut workspace = Workspace::blank();
    workspace.project.timeline = Some(timeline);
    workspace.planning_view.open = true;
    workspace.planning_view.reveal(scenes[0]);
    let ctx = egui::Context::default();
    ctx.global_style_mut(|style| style.animation_time = 0.0);
    let run = |workspace: &mut Workspace, events, modifiers| {
        ctx.run_ui(
            RawInput {
                events,
                modifiers,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960.0, 640.0))),
                ..Default::default()
            },
            |ui| workspace.draw_story_plan(ui),
        )
    };
    let key = |key, modifiers, pressed| Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    };
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    let position = |output: &FullOutput, title: &str| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.text() == title => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap()
    };

    for _ in 0..3 {
        let _ = run(&mut workspace, vec![], Modifiers::NONE);
    }
    let _ = run(
        &mut workspace,
        vec![key(Key::ArrowDown, Modifiers::SHIFT, true)],
        Modifiers::SHIFT,
    );
    let output = run(
        &mut workspace,
        vec![key(Key::ArrowDown, Modifiers::SHIFT, false)],
        Modifiers::SHIFT,
    );
    assert_eq!(
        workspace
            .project
            .timeline
            .as_ref()
            .unwrap()
            .stack(units[0], lines[0])
            .map(|scene| scene.id)
            .collect::<Vec<_>>(),
        [scenes[1], scenes[0], scenes[2]]
    );

    let source = position(&output, "Dawn");
    let target_top = position(&output, "Glass") - vec2(0.0, 10.0);
    let _ = run(
        &mut workspace,
        vec![Event::PointerMoved(source), button(source, true)],
        Modifiers::NONE,
    );
    let _ = run(
        &mut workspace,
        vec![Event::PointerMoved(pos2(source.x - 20.0, source.y))],
        Modifiers::NONE,
    );
    let _ = run(
        &mut workspace,
        vec![Event::PointerMoved(target_top)],
        Modifiers::NONE,
    );
    let _ = run(
        &mut workspace,
        vec![button(target_top, false)],
        Modifiers::NONE,
    );
    assert_eq!(
        workspace
            .project
            .timeline
            .as_ref()
            .unwrap()
            .stack(units[0], lines[0])
            .map(|scene| scene.id)
            .collect::<Vec<_>>(),
        [scenes[1], scenes[0], scenes[4], scenes[2]]
    );
}

#[test]
fn trashing_a_linked_binder_document_temporarily_disables_navigation() {
    let mut project = Project::new("Links");
    let manuscript_id = project.items[0].children[0].id;
    let mut timeline = Timeline::new();
    let mut card = Scene::new(timeline.units[0].id, timeline.plotlines[0].id);
    card.title = "Salt Relay".into();
    card.manuscript = Some(manuscript_id);
    let scene_id = card.id;
    timeline.scenes.push(card);
    project.timeline = Some(timeline);
    assert!(manuscript(&project, manuscript_id).is_some());
    assert!(project.trash(&[manuscript_id]));
    assert!(manuscript(&project, manuscript_id).is_none());
    assert!(project.validate().is_ok());
    assert_eq!(
        project
            .timeline
            .as_ref()
            .unwrap()
            .scene(scene_id)
            .unwrap()
            .manuscript,
        Some(manuscript_id)
    );
    let draft = project.items[0].id;
    assert!(project.move_into(&[manuscript_id], draft, None));
    assert!(manuscript(&project, manuscript_id).is_some());
}

#[test]
fn heading_insert_preserves_scene_addresses() {
    let Fixture {
        mut timeline,
        units,
        lines,
        scenes,
    } = Fixture::new();
    Heading::Column.insert(&mut timeline, 1);
    Heading::Plotline.insert(&mut timeline, 1);
    assert_eq!(timeline.units[2].id, units[1]);
    assert_eq!(timeline.plotlines[2].id, lines[1]);
    let scene = timeline.scene(scenes[4]).unwrap();
    assert_eq!((scene.unit, scene.plotline), (units[1], lines[0]));
    assert!(timeline.validate().is_ok());
}

#[test]
fn connectors_pair_cards_by_effective_color() {
    let rect = |x, y| egui::Rect::from_min_size(egui::pos2(x, y), vec2(80.0, 24.0));
    let previous = [
        (rect(0.0, 0.0), PlanColor::Teal),
        (rect(0.0, 28.0), PlanColor::Rose),
    ];
    let current = [
        (rect(100.0, 0.0), PlanColor::Teal),
        (rect(100.0, 28.0), PlanColor::Teal),
    ];
    let mut shapes = Vec::new();
    connect_cards(&mut shapes, &previous, &current, false);
    assert_eq!(shapes.len(), 2);
    for (shape, (target, _)) in shapes.iter().zip(current) {
        let egui::Shape::LineSegment { points, .. } = shape else {
            panic!("expected a connector");
        };
        assert_eq!(
            *points,
            [previous[0].0.right_center(), target.left_center()]
        );
    }
}

#[test]
fn planning_dialog_fits_contents_until_viewport_limit() {
    let measure = |content_size, viewport_size| {
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        let mut size = egui::Vec2::ZERO;
        for _ in 0..4 {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, viewport_size)),
                    ..Default::default()
                },
                |ui| {
                    size = planning_modal(ui.ctx(), Id::new("test planning dialog"), |ui| {
                        ui.allocate_space(content_size);
                    })
                    .response
                    .rect
                    .size();
                },
            );
        }
        size
    };
    let large = vec2(1200.0, 900.0);
    let fits = measure(vec2(400.0, 640.0), large);
    assert!(fits.y >= 640.0 && fits.y < large.y * 0.9, "{fits:?}");
    let small = vec2(440.0, 360.0);
    let overflow = measure(vec2(700.0, 640.0), small);
    assert!(
        (overflow - small * 0.9).abs().max_elem() <= 1.0,
        "{overflow:?}"
    );
}

#[test]
fn add_scene_button_reveals_on_hover_without_moving_its_target() {
    let ctx = egui::Context::default();
    let mut rect = egui::Rect::NOTHING;
    let mut draw = |events| {
        let output = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                rect = add_scene_button(ui, 200.0).rect;
            },
        );
        let visible = output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "Scene")
        });
        (rect, visible)
    };
    let (target, visible) = draw(vec![]);
    assert!(!visible);
    assert_eq!(
        draw(vec![egui::Event::PointerMoved(target.center())]),
        (target, true)
    );
    assert_eq!(draw(vec![egui::Event::PointerGone]), (target, false));
}

#[test]
fn double_click_heading_renames_with_enter_and_cancels_with_escape() {
    use egui::{Event, PointerButton, RawInput, Shape, pos2};

    for (heading, label) in [
        (Heading::Column, "Chapter 1"),
        (Heading::Plotline, "Beacon"),
    ] {
        let mut timeline = Fixture::new().timeline;
        let ctx = egui::Context::default();
        let mut edit = None;
        let mut time = 0.0;
        let mut draw = |events| {
            time += 0.1;
            let mut command = None;
            let output = ctx.run_ui(
                RawInput {
                    events,
                    time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(600.0, 400.0))),
                    ..Default::default()
                },
                |ui| heading.show(ui, &timeline, 0, &mut edit, &mut command),
            );
            let position = output.shapes.iter().find_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            });
            (position, command)
        };
        let press = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let position = draw(vec![]).0.unwrap();
        let click = |pressed| Event::PointerButton {
            pos: position,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for key in [Key::Escape, Key::Enter] {
            for _ in 0..2 {
                draw(vec![Event::PointerMoved(position), click(true)]);
                draw(vec![click(false)]);
            }
            draw(vec![]);
            draw(vec![Event::Text(" Revised".into())]);
            let (_, command) = draw(vec![press(key)]);
            if key == Key::Escape {
                assert!(command.is_none());
                assert_eq!(draw(vec![]).0, Some(position));
            } else {
                let Some(Command::RenameHeading(kind, id, title)) = command else {
                    panic!("expected a rename after Enter");
                };
                assert!(title.contains("Revised"), "{title}");
                drop(draw);
                kind.rename(&mut timeline, id, title.clone());
                match kind {
                    Heading::Column => assert_eq!(timeline.units[0].title, title),
                    Heading::Plotline => assert_eq!(timeline.plotlines[0].title, title),
                }
                break;
            }
        }
    }
}

#[test]
fn save_scene_shares_document_fields_and_last_placement_trash_is_undoable() {
    let ctx = egui::Context::default();
    let mut workspace = Workspace::blank();
    let timeline = Timeline::new();
    let unit = timeline.units[0].id;
    let line = timeline.plotlines[0].id;
    workspace.commit_timeline(Some(timeline));
    let mut scene = Scene::new(unit, line);
    scene.title = "The relay".into();
    scene.description = "Mira tests the lamp.".into();
    let scene_id = scene.id;
    workspace.save_planned_scene(scene);
    let document = workspace
        .project
        .timeline
        .as_ref()
        .unwrap()
        .scene(scene_id)
        .unwrap()
        .manuscript
        .unwrap();
    let original_compile = workspace.default_compile_selection();
    assert!(workspace.project.owns_timeline_document(document));
    assert!(!original_compile.contains(&document));

    workspace.project.get_mut(document).unwrap().text = "Original prose.".into();
    let mut book = scribbler::planning::Book::new("Second harbor".into());
    let book_timeline = Timeline::new();
    let book_unit = book_timeline.units[0].id;
    let book_line = book_timeline.plotlines[0].id;
    book.timeline = Some(book_timeline);
    let scope = TimelineScope::Book(book.id);
    workspace.project.story_series = Some(Series {
        title: "Harbor stories".into(),
        books: vec![book],
        manuscript_book: None,
    });
    assert!(workspace.link_binder_scene(scope, book_unit, book_line, document));
    workspace.planning_view.choose_scope(scope);
    let shortcut = workspace.project.planning_timeline(scope).unwrap().scenes[0].id;
    let mut draft = workspace
        .project
        .planning_timeline(scope)
        .unwrap()
        .scene(shortcut)
        .unwrap()
        .clone();
    draft.title = "The signal".into();
    draft.description = "A changed synopsis.".into();
    workspace.save_planned_scene(draft);
    let owner = workspace
        .project
        .timeline
        .as_ref()
        .unwrap()
        .scene(scene_id)
        .unwrap();
    assert_eq!(scene_title(&workspace.project, owner), "The signal");
    assert_eq!(
        scene_synopsis(&workspace.project, owner),
        "A changed synopsis."
    );
    assert_eq!(
        workspace.project.get(document).unwrap().text,
        "Original prose."
    );

    workspace.planning_view.choose_scope(TimelineScope::Main);
    workspace.delete_planned_scene(&ctx, scene_id);
    assert!(workspace.project.owns_timeline_document(document));
    workspace.planning_view.choose_scope(scope);
    workspace.delete_planned_scene(&ctx, shortcut);
    assert!(workspace.project.scene_document(document).is_none());
    assert_eq!(
        workspace.project.scene_document_placement_count(document),
        0
    );
    workspace.replay_timeline(false);
    assert!(workspace.project.owns_timeline_document(document));
    assert_eq!(
        workspace.project.scene_document_placement_count(document),
        1
    );
    assert_eq!(
        workspace.project.get(document).unwrap().text,
        "Original prose."
    );
    assert!(workspace.replay_timeline(true));
    assert!(workspace.project.scene_document(document).is_none());
    workspace.replay_timeline(false);
    assert!(workspace.move_planned_document_to_draft(document));
    assert!(workspace.default_compile_selection().contains(&document));
    assert!(!workspace.project.owns_timeline_document(document));
    workspace.replay_timeline(false);
    assert!(workspace.project.owns_timeline_document(document));
    assert_eq!(workspace.default_compile_selection(), original_compile);
}

#[test]
fn binder_link_and_timeline_move_preserve_source_document_location_and_compile() {
    let ctx = egui::Context::default();
    let mut workspace = Workspace::blank();
    let mut timeline = Timeline::new();
    timeline.units.push(Unit::default());
    let [first, next] = [timeline.units[0].id, timeline.units[1].id];
    let line = timeline.plotlines[0].id;
    workspace.commit_timeline(Some(timeline));
    let id = workspace.project.items[0].children[0].id;
    let original = workspace.project.items.clone();
    let original_compile = workspace.default_compile_selection();
    assert!(workspace.link_binder_scene(TimelineScope::Main, first, line, id));
    let scene = workspace.project.timeline.as_ref().unwrap().scenes[0].id;
    assert!(workspace.move_binder_scene(TimelineScope::Main, scene, next, line));
    workspace.delete_planned_scene(&ctx, scene);
    assert_eq!(workspace.project.items, original);
    assert_eq!(workspace.default_compile_selection(), original_compile);
    workspace.replay_timeline(false);
    let scene = workspace
        .project
        .timeline
        .as_ref()
        .unwrap()
        .scene(scene)
        .unwrap();
    assert_eq!((scene.unit, scene.manuscript), (next, Some(id)));
    assert_eq!(workspace.project.items, original);
}

#[test]
fn preservation_walkthrough_recovers_binder_documents_and_continuity_from_zip() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use image::ImageEncoder;
    use scribbler::{
        backup::{BackupEntry, recover_project},
        maps::{Map, MapPin, MapPosition, MapTarget},
        metadata::StoryType,
        organization::ReferenceTarget,
        project::Attachment,
        rich_text::RichText,
    };

    let files = TestFiles::new();
    let path = files.0.join("Draft.scbr");
    let zip = files.0.join("Draft.zip");
    let recovered = files.0.join("Recovered.scbr");
    let mut workspace = Workspace::blank();
    let draft = workspace.project.items[0].id;
    let research = workspace.project.items[1].id;
    let first = workspace.project.items[0].children[0].id;
    let mut chapter = Item::new("Chapter", Kind::Folder);
    chapter.included = false;
    let chapter_id = chapter.id;
    assert!(workspace.project.insert(chapter, draft, None));
    assert!(workspace.project.file_items(&[first], chapter_id));

    let mut place = Item::new("Harbor", Kind::Text);
    place.text = "Stone quay".into();
    place.metadata.story_type = Some(StoryType::Place);
    let place_id = place.id;
    assert!(workspace.project.insert(place, research, None));
    let mut image = Item::new("Atlas", Kind::Text);
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&[10, 31, 120, 255], 1, 1, image::ExtendedColorType::Rgba8)
        .unwrap();
    image.attachments.push(Attachment {
        name: "Atlas.png".into(),
        data_base64: STANDARD.encode(&png),
    });
    let image_id = image.id;
    assert!(workspace.project.insert(image, research, None));
    let mut map = Map::new("Coast", image_id);
    let mut pin = MapPin::new("Harbor", MapPosition { x: 2500, y: 3000 });
    let link_id = pin.add_link(MapTarget::Document(place_id)).unwrap();
    let pin_id = pin.id;
    map.pins.push(pin);
    workspace.project.maps.push(map.clone());

    let item = workspace.project.get_mut(first).unwrap();
    item.title = "Scene".into();
    item.text = "Harbor lights".into();
    item.notes = Some("Check tide".into());
    item.label = Some("Revision".into());
    let mut rich = RichText::default();
    assert!(rich.set_link(&item.text, 0..6, ReferenceTarget::Item(place_id)));
    item.rich_text = Some(rich);
    item.text_snapshots.push(item.snapshot("Before revision"));
    let mut second = Item::new("Scene", Kind::Text);
    second.text = "Mira returns".into();
    let second_id = second.id;
    assert!(workspace.project.insert(second, chapter_id, None));

    let timeline = Timeline::new();
    let mut scene = Scene::new(timeline.units[0].id, timeline.plotlines[0].id);
    scene.title = "Planning scene".into();
    scene.reference_documents.push(place_id);
    workspace.commit_timeline(Some(timeline));
    workspace.save_planned_scene(scene);
    let timeline = workspace.project.timeline.clone().unwrap();
    let planned_id = timeline.scenes[0].manuscript.unwrap();
    workspace.project.get_mut(planned_id).unwrap().text = "Planning prose".into();

    assert!(workspace.project.trash(&[first]));
    assert!(workspace.save_project_at(path.clone(), false, false));
    workspace.project = Project::read(&path).unwrap();
    assert!(workspace.project.item_is_trashed(first));
    assert!(workspace.project.file_items(&[first], chapter_id));
    assert_eq!(workspace.default_compile_selection(), [second_id, first]);
    assert!(workspace.save_project_at(path.clone(), false, false));

    backup_to_path(&path, &zip, Compression::Zip).unwrap();
    recover_project(
        &BackupEntry {
            path: zip,
            project_id: workspace.project.id,
            source_name: None,
            created_at: std::time::SystemTime::now(),
            compression: Compression::Zip,
        },
        &recovered,
    )
    .unwrap();
    workspace.open_project_at(recovered);
    workspace.maps_open_link(map.id, pin_id, link_id, None);
    assert_eq!(workspace.selected, Some(place_id));
    workspace.open_planned_manuscript(planned_id);
    assert_eq!(workspace.selected, Some(planned_id));
    assert_eq!(workspace.project.maps, [map]);
    assert_eq!(workspace.project.timeline, Some(timeline));
    assert_eq!(
        workspace.project.get(planned_id).unwrap().text,
        "Planning prose"
    );
    assert_eq!(workspace.project.get(place_id).unwrap().text, "Stone quay");
    let attachment = &workspace.project.get(image_id).unwrap().attachments[0];
    assert_eq!(STANDARD.decode(&attachment.data_base64).unwrap(), png);
    let item = workspace.project.get(first).unwrap();
    assert_eq!(item.notes.as_deref(), Some("Check tide"));
    assert_eq!(item.label.as_deref(), Some("Revision"));
    assert_eq!(item.text_snapshots[0].rich_text, item.rich_text);
    assert_eq!(
        item.rich_text.as_ref().unwrap().links()[0].target,
        ReferenceTarget::Item(place_id)
    );
    let selection = workspace.default_compile_selection();
    assert_eq!(selection, [second_id, first]);
    workspace.compile_settings.format = CompileFormat::PlainText;
    let output = files.0.join("Manuscript.txt");
    workspace.compile_to(&selection, &output).unwrap();
    assert_eq!(
        fs::read_to_string(output).unwrap(),
        "Mira returns\n\nHarbor lights"
    );
}

#[test]
fn timeline_edit_beside_keeps_the_placement_and_edits_the_binder_document() {
    use egui::accesskit::{Action, ActionRequest, TreeId};

    let mut workspace = Workspace::blank();
    let mut timeline = Timeline::new();
    let mut other = Scene::new(timeline.units[0].id, timeline.plotlines[0].id);
    other.title = "Calm".into();
    let other_placement = other.id;
    timeline.scenes.push(other);
    let mut scene = Scene::new(timeline.units[0].id, timeline.plotlines[0].id);
    scene.title = "Storm".into();
    let placement = scene.id;
    workspace.commit_timeline(Some(timeline));
    workspace.save_planned_scene(scene);
    let document = workspace
        .project
        .timeline
        .as_ref()
        .unwrap()
        .scene(placement)
        .unwrap()
        .manuscript
        .unwrap();
    workspace.planning_view.show_planning_page(Page::Timeline);
    workspace.planning_view.reveal(other_placement);
    let original_draft = workspace.default_compile_selection();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let frame = |workspace: &mut Workspace, events| {
        ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960.0, 650.0),
                )),
                ..Default::default()
            },
            |ui| workspace.draw_story_plan(ui),
        )
    };
    let position = crate::toolbar_icons::control_position;
    let action = |output: &egui::FullOutput, label, action| {
        let (target, _) = output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label) && node.supports_action(action))
            .unwrap_or_else(|| panic!("missing {action:?} for {label}"));
        egui::Event::AccessKitActionRequest(ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: *target,
            data: None,
        })
    };
    let actions = [
        "Edit Scene Details…",
        "Open Document",
        "Edit Beside Timeline",
        "Reveal in Binder",
        "Move to Draft",
        "Move Scene ⏵",
        "Remove Scene…",
    ];
    frame(&mut workspace, vec![]);
    let output = frame(&mut workspace, vec![]);
    assert_eq!(workspace.planning_view.selected, Some(other_placement));
    assert!(position(&output, "Scene Actions").is_some());
    for label in actions {
        assert!(position(&output, label).is_none(), "{label}");
    }

    let pos = position(&output, "Storm").unwrap();
    let secondary = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(
        &mut workspace,
        vec![egui::Event::PointerMoved(pos), secondary(true)],
    );
    frame(&mut workspace, vec![secondary(false)]);
    let output = frame(&mut workspace, vec![]);
    assert_eq!(workspace.planning_view.selected, Some(placement));
    for label in actions {
        assert!(position(&output, label).is_some(), "{label}");
    }
    frame(
        &mut workspace,
        vec![action(&output, "Move Scene ⏵", Action::Click)],
    );
    let output = frame(&mut workspace, vec![]);
    frame(
        &mut workspace,
        vec![action(&output, "Earlier in Stack", Action::Click)],
    );
    assert_eq!(
        workspace.project.timeline.as_ref().unwrap().scenes[0].id,
        placement
    );
    assert_eq!(workspace.default_compile_selection(), original_draft);

    let key = |key, pressed| egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    let output = frame(&mut workspace, vec![]);
    assert!(position(&output, "Open Document").is_none());
    frame(
        &mut workspace,
        vec![action(&output, "Scene Actions", Action::Focus)],
    );
    frame(&mut workspace, vec![key(Key::Enter, true), key(Key::Enter, false)]);
    let output = frame(&mut workspace, vec![]);
    for label in actions {
        assert!(position(&output, label).is_some(), "{label}");
    }
    for _ in 0..2 {
        frame(&mut workspace, vec![key(Key::Tab, true), key(Key::Tab, false)]);
    }
    frame(&mut workspace, vec![key(Key::Enter, true), key(Key::Enter, false)]);
    assert!(workspace.planning_view.open);
    assert_eq!(workspace.planning_view.selected, Some(placement));
    assert_eq!(workspace.copyholders.navigation_item(false), Some(document));
    let dock = frame(&mut workspace, vec![]);
    assert!(dock
        .platform_output
        .accesskit_update
        .unwrap()
        .nodes
        .iter()
        .any(|(_, node)| node.value() == Some("Storm")));
    let item = workspace.project.get_mut(document).unwrap();
    item.title = "Storm at dusk".into();
    item.text = "The light went out.".into();
    let scene = workspace
        .project
        .timeline
        .as_ref()
        .unwrap()
        .scene(placement)
        .unwrap();
    assert_eq!(scene_title(&workspace.project, scene), "Storm at dusk");
    let output = frame(&mut workspace, vec![]);
    frame(
        &mut workspace,
        vec![action(&output, "Scene Actions", Action::Click)],
    );
    let output = frame(&mut workspace, vec![]);
    frame(
        &mut workspace,
        vec![action(&output, "Open Document", Action::Click)],
    );
    assert!(!workspace.planning_view.open);
    assert_eq!(workspace.selected, Some(document));
    assert_eq!(
        workspace.project.get(document).unwrap().text,
        "The light went out."
    );
    assert_eq!(workspace.default_compile_selection(), original_draft);
}
