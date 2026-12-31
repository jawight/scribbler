use crate::Kind;
use std::{fs, path::PathBuf};

use egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, vec2};
use scribbler::{
    metadata::{Choice, FieldDefinition, FieldKind, FieldValue},
    planning::{BibleField, PlanColor, Plotline, Scene, SceneField, Timeline, Unit},
};
use uuid::Uuid;

use super::*;
use crate::{CompileFormat, planning_view::Page};

struct Files(PathBuf);

impl Files {
    fn new() -> Self {
        let folder =
            std::env::temp_dir().join(format!("scribbler-template-tests-{}", Uuid::new_v4()));
        fs::create_dir(&folder).unwrap();
        Self(folder)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn field(name: &str, paragraph: bool) -> SceneField {
    SceneField {
        id: Uuid::new_v4(),
        name: name.into(),
        paragraph,
    }
}

fn character_field(name: &str, paragraph: bool) -> BibleField {
    BibleField {
        record_kind: RecordKind::Character,
        definition: FieldDefinition::new(name, FieldKind::Text),
        paragraph,
    }
}

#[test]
fn saved_plot_appends_independent_stacks_and_undo_preserves_binder_and_compile() {
    let files = Files::new();
    let mut source = Timeline::new();
    source.unit_label = "Beat".into();
    source.units.push(Unit::default());
    source.plotlines[0].title = "Beacon".into();
    source.plotlines.push(Plotline {
        id: Uuid::new_v4(),
        title: "Debt".into(),
        color: PlanColor::Moss,
    });
    source.fields.push(field("Tide", false));
    for (title, unit, lane) in [
        ("Spark", 0, 0),
        ("Ash", 0, 0),
        ("Glass", 0, 0),
        ("Bill", 0, 1),
        ("Dawn", 1, 0),
    ] {
        let mut scene = Scene::new(source.units[unit].id, source.plotlines[lane].id);
        scene.title = title.into();
        source.scenes.push(scene);
    }
    source.scenes[0].description = "The lantern relay is cold.".into();
    source.scenes[0]
        .attributes
        .insert(source.fields[0].id, "High".into());
    source.scenes[0].manuscript = Some(Uuid::new_v4());
    source.scenes[0].bible_links.push(Uuid::new_v4());

    let mut workspace = Workspace::blank();
    let template_path = files.path("Salt Relay.scribbler-template");
    let snapshot = Template::plot("Plot".into(), &source);
    workspace.finish_story_template_save(snapshot, Some(template_path.clone()), |_| panic!());
    assert!(workspace.problem.is_none());
    source.scenes[0].title = "Edited source".into();
    let stored = Template::read(&template_path).unwrap();
    assert_eq!(stored.name, "Salt Relay");
    let mut initial = Timeline::new();
    initial.plotlines[0].title = "Keep".into();
    initial.fields.push(field("tide", false));
    let mut keep = Scene::new(initial.units[0].id, initial.plotlines[0].id);
    keep.title = "Keep".into();
    let manuscript = &mut workspace.project.items[0].children[0];
    manuscript.text = "My separate manuscript.".into();
    keep.manuscript = Some(manuscript.id);
    initial.scenes.push(keep);
    workspace.commit_timeline(Some(initial.clone()));
    let binder = workspace.project.items.clone();
    workspace.compile_settings.format = CompileFormat::PlainText;
    let selection = workspace.default_compile_selection();
    let compile_before = files.path("before.txt");
    workspace.compile_to(&selection, &compile_before).unwrap();

    workspace.apply_story_template(&stored);
    let applied = workspace.project.timeline.clone().unwrap();
    assert_eq!(&applied.scenes[..1], &initial.scenes);
    assert_eq!(applied.unit_title(1), "Beat 1");
    assert_eq!(applied.unit_title(2), "Beat 2");
    assert_eq!(applied.fields, initial.fields);
    assert_eq!(applied.scenes[1].attributes[&initial.fields[0].id], "High");
    assert_eq!(applied.scenes[1].description, "The lantern relay is cold.");
    assert_eq!(
        applied
            .stack(applied.units[1].id, applied.plotlines[1].id)
            .map(|scene| scene.title.as_str())
            .collect::<Vec<_>>(),
        ["Spark", "Ash", "Glass"]
    );
    for (scene, original) in applied.scenes[1..].iter().zip(&source.scenes) {
        assert_ne!(scene.id, original.id);
        assert!(
            workspace
                .project
                .owns_timeline_document(scene.manuscript.unwrap())
        );
        assert!(scene.bible_links.is_empty());
    }
    let mut revised = applied.clone();
    revised.scenes[1].title = "Independently edited".into();
    workspace.commit_timeline(Some(revised));
    workspace.apply_story_template(&stored);
    let repeated = workspace.project.timeline.as_ref().unwrap();
    assert_eq!(repeated.scenes[1].title, "Independently edited");
    assert_eq!(repeated.scenes[6].title, "Spark");
    assert_ne!(repeated.scenes[1].id, repeated.scenes[6].id);
    workspace.replay_timeline(false);
    assert_eq!(workspace.project.timeline.as_ref().unwrap().scenes.len(), 6);
    workspace.replay_timeline(false);
    assert_eq!(workspace.project.timeline, Some(applied.clone()));

    let project_path = files.path("project.scbr");
    workspace.project.write(&project_path).unwrap();
    let reopened = Project::read(&project_path).unwrap();
    assert_eq!(reopened.timeline, Some(applied));
    assert_eq!(
        reopened
            .items
            .iter()
            .filter(|item| matches!(item.kind, Kind::Draft | Kind::Research))
            .collect::<Vec<_>>(),
        binder
            .iter()
            .filter(|item| matches!(item.kind, Kind::Draft | Kind::Research))
            .collect::<Vec<_>>(),
    );
    workspace.replay_timeline(false);
    workspace.project.write(&project_path).unwrap();
    assert_eq!(
        Project::read(&project_path).unwrap().timeline,
        Some(initial)
    );
    assert_eq!(workspace.default_compile_selection(), selection);
    let compile_after = files.path("after.txt");
    workspace.compile_to(&selection, &compile_after).unwrap();
    assert_eq!(
        fs::read(compile_before).unwrap(),
        fs::read(compile_after).unwrap()
    );
}

#[test]
fn field_templates_reuse_names_preserve_answers_and_round_trip() {
    let files = Files::new();
    let mut workspace = Workspace::blank();
    let mut source = Timeline::new();
    source.fields = vec![field("Tide", false), field("Risk", true)];
    let scenes = Template::scene_fields("Scene plan".into(), &source);
    let mut source_bible = workspace.project.story_bible.clone();
    source_bible.fields = vec![
        character_field("Watch", false),
        character_field("Oath", true),
    ];
    let mut uniform = character_field("Uniform", false);
    uniform.definition.kind = FieldKind::List;
    uniform.definition.options.push(Choice::new("Green"));
    source_bible.fields.push(uniform);
    let characters = Template::character_fields("Character plan".into(), &source_bible);
    let scenes_path = files.path("scene.scribbler-template");
    let characters_path = files.path("character.scribbler-template");
    scenes.write(&scenes_path).unwrap();
    characters.write(&characters_path).unwrap();
    let scenes = Template::read(&scenes_path).unwrap();
    let characters = Template::read(&characters_path).unwrap();

    workspace.apply_story_template(&scenes);
    workspace.apply_story_template(&characters);
    let mut plan = PlanState::capture(&workspace.project);
    let mut mira = scribbler::project::Item::new("Mira", scribbler::project::Kind::Text);
    mira.metadata.story_type = Some(scribbler::metadata::StoryType::Person);
    let watch = plan.fields[0].id;
    let oath = plan.fields[1].id;
    mira.metadata.custom.insert(watch, FieldValue::Text("Night".into()));
    mira.metadata.custom.insert(oath, FieldValue::Text("First line.\nSecond line.".into()));
    let research = workspace.project.items[1].id;
    assert!(workspace.project.insert(mira.clone(), research, None));
    let timeline = plan.timeline.as_mut().unwrap();
    let tide = timeline.fields[0].id;
    let mut ash = Scene::new(timeline.units[0].id, timeline.plotlines[0].id);
    assert!(ash.attributes.is_empty());
    ash.title = "Ash".into();
    ash.attributes.insert(tide, "High".into());
    timeline.scenes.push(ash.clone());
    workspace.commit_plan(plan.clone());
    workspace.apply_story_template(&scenes);
    workspace.apply_story_template(&characters);
    assert!(PlanState::capture(&workspace.project) == plan);
    assert_ne!(
        plan.fields[2].options[0].id,
        source_bible.fields[2].definition.options[0].id
    );

    workspace.replay_timeline(false);
    assert!(workspace.project.timeline.as_ref().unwrap().scenes.is_empty());
    workspace.replay_timeline(false);
    assert!(workspace.project.metadata.fields.is_empty());
    workspace.replay_timeline(false);
    assert!(workspace.project.timeline.is_none());
    workspace.replay_timeline(true);
    workspace.replay_timeline(true);
    workspace.replay_timeline(true);
    let path = files.path("fields.scbr");
    workspace.project.write(&path).unwrap();
    let reopened = Project::read(&path).unwrap();
    assert_eq!(reopened.timeline.as_ref().unwrap().scenes, [ash]);
    assert_eq!(reopened.get(mira.id), Some(&mira));
    assert_eq!(reopened.metadata.fields, plan.fields);
}

#[test]
fn opening_and_canceling_a_template_does_not_apply_it() {
    let files = Files::new();
    let destination = files.path("Last Ferry.scribbler-template");
    let template = Starter::LastFerry.template();
    template.write(&destination).unwrap();
    let saved = fs::read(&destination).unwrap();
    let mut workspace = Workspace::blank();
    workspace.finish_story_template_save(template.clone(), None, |_| panic!());
    workspace.finish_story_template_save(
        template,
        Some(destination.with_extension("txt")),
        |path| {
            assert_eq!(path, destination);
            false
        },
    );
    assert_eq!(fs::read(&destination).unwrap(), saved);
    workspace.planning_view.open = true;
    workspace.planning_view.page = Page::Templates;
    workspace.open_story_template(&destination);
    assert!(workspace.project.timeline.is_none());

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
    let _ = run(&mut workspace, vec![]);
    let output = run(&mut workspace, vec![]);
    click(&mut workspace, &output, "Cancel");
    assert!(workspace.project.timeline.is_none());
    assert!(!workspace.planning_view.templates.dialog_open());

    let output = run(&mut workspace, vec![]);
    click(&mut workspace, &output, "Use The Last Ferry");
    let _ = run(&mut workspace, vec![]);
    let output = run(&mut workspace, vec![]);
    click(&mut workspace, &output, "Apply Template");
    assert_eq!(workspace.project.timeline.as_ref().unwrap().scenes.len(), 4);
    workspace.replay_timeline(false);
    assert!(workspace.project.timeline.is_none());
}
