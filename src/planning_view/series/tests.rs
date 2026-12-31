use std::{fs, path::PathBuf};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, vec2};
use image::ImageEncoder as _;
use scribbler::{
    planning::{BibleRecord, RecordKind, Scene, Timeline, templates::Starter},
    rich_text::{ImageSource, InlineImage},
};

use super::*;
use crate::{CompileFormat, planning_view::templates::TemplateCommand};

struct TestFiles(PathBuf);

impl TestFiles {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("scribbler-series-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TestFiles {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Harness(egui::Context);

impl Harness {
    fn new() -> Self {
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        Self(ctx)
    }

    fn frame(&self, workspace: &mut Workspace, events: Vec<Event>) -> FullOutput {
        self.0.run_ui(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1080.0, 800.0))),
                ..Default::default()
            },
            |ui| workspace.draw_story_plan(ui),
        )
    }

    fn click(&self, workspace: &mut Workspace, label: &str) {
        let _ = self.frame(workspace, vec![]);
        let output = self.frame(workspace, vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing control {label}"));
        let button = |pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        let _ = self.frame(workspace, vec![Event::PointerMoved(pos), button(true)]);
        let _ = self.frame(workspace, vec![button(false)]);
    }
}

fn cover(name: &str, color: [u8; 4]) -> InlineImage {
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&color, 1, 1, image::ExtendedColorType::Rgba8)
        .unwrap();
    InlineImage {
        id: Uuid::new_v4(),
        name: format!("{name}.png"),
        anchor: 0,
        source: ImageSource::Embedded(STANDARD.encode(&png).into()),
        equation: None,
    }
}

fn make_timeline(title: &str, character: Option<Uuid>) -> Timeline {
    let mut timeline = Timeline::new();
    let mut scene = Scene::new(timeline.units[0].id, timeline.plotlines[0].id);
    scene.title = title.into();
    scene.bible_links.extend(character);
    timeline.scenes.push(scene);
    timeline
}

fn book_details(
    book: &mut Book,
    title: &str,
    genre: &str,
    premise: &str,
    theme: &str,
    color: [u8; 4],
) {
    book.title = title.into();
    book.genre = genre.into();
    book.premise = premise.into();
    book.theme = theme.into();
    book.cover = Some(cover(title, color));
}

fn fixture() -> (Workspace, Uuid, Uuid, Uuid) {
    let mut workspace = Workspace::blank();
    let mut mira = BibleRecord::new(RecordKind::Character);
    mira.name = "Mira".into();
    let mut penn = BibleRecord::new(RecordKind::Character);
    penn.name = "Penn".into();
    workspace.project.story_bible.records = vec![mira.clone(), penn.clone()];
    workspace.commit_timeline(Some(make_timeline("Lock", Some(mira.id))));
    workspace.run_series_command(SeriesCommand::Enable);
    let mut plan = PlanState::capture(&workspace.project);
    let series = plan.series.as_mut().unwrap();
    series.title = "Signal Coast".into();
    let first = &mut series.books[0];
    book_details(
        first,
        "Low Water",
        "Mystery",
        "The lock holds a secret.",
        "Trust",
        [19, 76, 91, 255],
    );
    let first = first.id;
    let mut second = Book::new("High Water".into());
    book_details(
        &mut second,
        "High Water",
        "Adventure",
        "The quay disappears.",
        "Return",
        [201, 96, 37, 255],
    );
    second.timeline = Some(make_timeline("Gate", Some(mira.id)));
    let second_id = second.id;
    series.books.push(second);
    plan.timeline = Some(make_timeline("Return", Some(mira.id)));
    plan.bible.records[0].books = vec![first, second_id];
    plan.bible.records[1].books = vec![first];
    workspace.commit_plan(plan);
    (workspace, first, second_id, mira.id)
}

#[test]
fn series_enable_and_book_creation_keep_timelines_independent() {
    let mut workspace = Workspace::blank();
    workspace.project.title = "Low Water".into();
    workspace.planning_view.open = true;
    workspace.planning_view.page = Page::Series;
    let standalone = make_timeline("Lock", None);
    workspace.commit_timeline(Some(standalone.clone()));
    let harness = Harness::new();

    harness.click(&mut workspace, "Start Series");
    let first = workspace.project.planning_books()[0].id;
    assert_eq!(
        workspace
            .project
            .planning_timeline(TimelineScope::Book(first)),
        Some(&standalone)
    );
    assert!(
        workspace
            .project
            .planning_timeline(TimelineScope::Main)
            .is_none()
    );
    workspace.replay_timeline(false);
    assert!(workspace.project.story_series.is_none());
    assert_eq!(workspace.project.timeline, Some(standalone.clone()));
    workspace.replay_timeline(true);

    harness.click(&mut workspace, "Add Book…");
    let Some(Dialog::Book(draft)) = &mut workspace.planning_view.series.dialog else {
        panic!("Book editor did not open");
    };
    book_details(
        draft,
        "High Water",
        "Adventure",
        "Find the low island.",
        "Return",
        [171, 83, 69, 255],
    );
    let second = draft.id;
    harness.click(&mut workspace, "Save Book");
    assert_eq!(workspace.project.planning_books().len(), 2);

    workspace
        .planning_view
        .choose_scope(TimelineScope::Book(second));
    workspace.commit_timeline(Some(make_timeline("Gate", None)));
    harness.click(&mut workspace, "Series Timeline");
    assert_eq!(workspace.planning_view.scope, TimelineScope::Main);
    let output = harness.frame(&mut workspace, vec![]);
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
        Shape::Text(text) if text.galley.text() == "Create Timeline")));
    workspace.commit_timeline(Some(make_timeline("Return", None)));

    let names: Vec<_> = workspace
        .project
        .planning_timelines()
        .map(|(_, timeline)| timeline.scenes[0].title.as_str())
        .collect();
    assert_eq!(names, ["Return", "Lock", "Gate"]);
    assert_eq!(
        workspace
            .project
            .planning_timeline(TimelineScope::Book(first)),
        Some(&standalone)
    );
    assert!(workspace.project.validate().is_ok());
}

#[test]
fn recurring_record_navigation_rename_delete_undo_and_book_order_survive_reopen() {
    let (mut workspace, first, second, mira) = fixture();
    let series = workspace.project.story_series.clone().unwrap();
    let binder = workspace.project.items.clone();
    let mut plan = PlanState::capture(&workspace.project);
    let record = plan
        .bible
        .records
        .iter_mut()
        .find(|record| record.id == mira)
        .unwrap();
    record.name = "Mira Sedge".into();
    workspace.commit_plan(plan);
    let mut removed = PlanState::capture(&workspace.project);
    removed.remove_bible_record(mira);
    workspace.commit_plan(removed);
    assert!(workspace.project.story_bible.record(mira).is_none());
    for (_, timeline) in workspace.project.planning_timelines() {
        assert!(timeline.scenes[0].bible_links.is_empty());
    }
    workspace.replay_timeline(false);
    assert_eq!(
        workspace.project.story_bible.record(mira).unwrap().name,
        "Mira Sedge"
    );
    for (_, timeline) in workspace.project.planning_timelines() {
        assert_eq!(timeline.scenes[0].bible_links, [mira]);
    }
    workspace.run_series_command(SeriesCommand::Reorder {
        id: second,
        offset: -1,
    });
    let files = TestFiles::new();
    let path = files.0.join("Signal Coast.scbr");
    assert!(workspace.save_project_at(path.clone(), false, false));
    let reopened = Project::read(path).unwrap();
    assert_eq!(reopened.items, binder);
    assert_eq!(
        reopened.planning_books(),
        [series.books[1].clone(), series.books[0].clone()]
    );
    let mut reopened_view = PlanningView::default();
    reopened_view.sync_scope(&reopened);
    assert_eq!(reopened_view.scope, TimelineScope::Book(first));
    reopened_view.choose_scope(TimelineScope::Main);
    reopened_view.sync_scope(&reopened);
    assert_eq!(reopened_view.scope, TimelineScope::Main);
    assert_eq!(
        reopened.story_bible.record(mira).unwrap().books,
        [first, second]
    );
    for book in reopened.planning_books() {
        assert!(
            !reopened
                .inline_image_bytes(book.cover.as_ref().unwrap())
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn independent_exports_and_scoped_templates_preserve_manuscript_compile() {
    let (mut workspace, first, second, _) = fixture();
    workspace.compile_settings.format = CompileFormat::PlainText;
    workspace.project.items[0].children[0].text = "First manuscript paragraph.".into();
    let files = TestFiles::new();
    let selected = workspace.default_compile_selection();
    let before = files.0.join("Before.txt");
    workspace.compile_to(&selected, &before).unwrap();
    for (scope, title) in [
        (TimelineScope::Book(first), "Lock"),
        (TimelineScope::Book(second), "Gate"),
        (TimelineScope::Main, "Return"),
    ] {
        workspace.planning_view.choose_scope(scope);
        let dest = files.0.join(format!("{title}.txt"));
        assert!(workspace.finish_story_outline(Some(dest.clone()), |_| panic!()));
        let exported = fs::read_to_string(&dest).unwrap();
        assert_eq!(exported, format!("Chapter 1\n\n{title} (Main plot)\n\n"));
        assert!(!workspace.finish_story_outline(None, |_| panic!()));
        assert_eq!(fs::read_to_string(&dest).unwrap(), exported);
    }
    let original = PlanState::capture(&workspace.project);
    workspace
        .planning_view
        .choose_scope(TimelineScope::Book(second));
    workspace.run_template_command(TemplateCommand::Apply(Starter::ALL[0].template()));
    assert!(
        workspace
            .project
            .planning_timeline(TimelineScope::Book(second))
            .unwrap()
            .scenes
            .len()
            > 1
    );
    assert_eq!(workspace.project.timeline, original.timeline);
    assert_eq!(
        workspace.project.planning_books()[0],
        original.series.as_ref().unwrap().books[0]
    );
    workspace.replay_timeline(false);
    assert!(PlanState::capture(&workspace.project) == original);
    let after = files.0.join("After.txt");
    assert_eq!(workspace.default_compile_selection(), selected);
    workspace.compile_to(&selected, &after).unwrap();
    assert_eq!(fs::read(before).unwrap(), fs::read(after).unwrap());
}

#[test]
fn validation_rejects_dangling_book_associations_and_book_scene_links() {
    let (mut workspace, _, _, _) = fixture();
    workspace.project.story_bible.records[0]
        .books
        .push(Uuid::new_v4());
    assert!(workspace.project.validate().is_err());
    workspace.project.story_bible.records[0].books.pop();
    assert!(workspace.project.validate().is_ok());
    let first = &mut workspace.project.story_series.as_mut().unwrap().books[0];
    first.timeline.as_mut().unwrap().scenes[0]
        .bible_links
        .push(Uuid::new_v4());
    assert!(workspace.project.validate().is_err());
}
