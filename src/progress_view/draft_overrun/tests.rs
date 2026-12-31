use super::*;
use eframe::egui::{RawInput, epaint::Shape};
use scribbler::project::Project;

fn workspace() -> Workspace {
    let mut workspace = Workspace::blank();
    let progress = workspace
        .project
        .targets
        .get_or_insert_with(Default::default);
    progress.writing_goal = Some(Goal {
        amount: 200,
        unit: Unit::Words,
    });
    progress.target_options = TargetOptions {
        show_overrun: true,
        overrun: 50,
        notify: true,
        ..Default::default()
    };
    workspace
}

fn text(workspace: &mut Workspace, value: String) {
    workspace
        .project
        .get_mut(workspace.selected.unwrap())
        .unwrap()
        .text = value;
}

fn has_text(shape: &Shape, label: &str) -> bool {
    match shape {
        Shape::Text(shape) => shape.galley.text() == label,
        Shape::Vec(children) => children.iter().any(|shape| has_text(shape, label)),
        _ => false,
    }
}

#[test]
fn dto_t01_panel_and_toolbar_use_independent_thresholds() {
    let ctx = egui::Context::default();
    let mut workspace = workspace();
    workspace.show_targets = true;
    let goal = workspace
        .project
        .targets
        .as_ref()
        .unwrap()
        .writing_goal
        .unwrap();
    for (count, expected) in [
        (199, None),
        (200, None),
        (202, None),
        (230, None),
        (250, None),
        (251, Some(0.004)),
        (375, Some(0.5)),
        (500, Some(1.0)),
    ] {
        text(&mut workspace, "word ".repeat(count));
        let progress = workspace.project.targets.as_ref().unwrap();
        let options = &progress.target_options;
        let total = workspace.scoped_target_statistics(progress).writing.words as u64;
        assert_eq!(total, count as u64);
        assert_eq!(
            primary_fraction(total, goal.amount),
            (count as f32 / 200.0).min(1.0)
        );
        assert_eq!(panel_overrun(goal, options, total), expected);
        assert_eq!(
            toolbar_overrun(goal, options, total),
            (count > 202).then(|| ((count - 202) as f32 / 202.0).min(1.0))
        );
        workspace.recount_text_targets_with_notification(&ctx, |_| {});
        let render = |workspace: &mut Workspace| {
            ctx.run_ui(RawInput::default(), |ui| {
                workspace.draft_toolbar_progress(ui);
                workspace.targets_dialog(ui.ctx(), true);
            })
        };
        let _ = render(&mut workspace);
        let frame = render(&mut workspace);
        for label in [format!("{count} words"), "200".into()] {
            assert!(
                frame
                    .shapes
                    .iter()
                    .any(|shape| has_text(&shape.shape, &label)),
                "{label}"
            );
        }
        let secondary = ctx.global_style().visuals.warn_fg_color;
        let fills: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                Shape::Rect(rect) if rect.fill == secondary => Some(rect.rect.size()),
                _ => None,
            })
            .collect();
        assert_eq!(fills.iter().any(|fill| fill.y == 14.0), expected.is_some());
        assert_eq!(fills.iter().any(|fill| fill.y == 6.0), count > 202);
    }
    let options = &mut workspace.project.targets.as_mut().unwrap().target_options;
    assert!(apply_allowance(options, "0"));
    assert_eq!(panel_overrun(goal, options, 200), None);
    assert_eq!(panel_overrun(goal, options, 250), Some(0.25));
    assert_eq!(toolbar_overrun(goal, options, 202), None);
}

#[test]
fn dto_t02_notification_direction_and_priority() {
    let ctx = egui::Context::default();
    let mut workspace = workspace();
    let check = |workspace: &mut Workspace, count, expected: Option<&str>| {
        text(workspace, "word ".repeat(count));
        let mut request = None;
        workspace.recount_text_targets_with_notification(&ctx, |message| request = Some(message));
        let expected = expected.map(|message| format!("{message}. {count} words."));
        assert_eq!(request, expected);
        let progress = workspace.project.targets.as_ref().unwrap();
        assert_eq!(
            workspace.scoped_target_statistics(progress).writing.words,
            count as i64
        );
    };
    for (count, expected) in [
        (199, None),
        (200, Some("Draft goal reached")),
        (250, None),
        (251, Some("Draft overrun")),
        (260, None),
        (250, Some("Draft is back within range")),
        (200, None),
        (199, Some("Draft is under goal")),
        (251, Some("Draft goal reached")),
        (199, Some("Draft is under goal")),
    ] {
        check(&mut workspace, count, expected);
    }
    workspace
        .project
        .targets
        .as_mut()
        .unwrap()
        .target_options
        .overrun = 0;
    check(&mut workspace, 199, None);
    check(&mut workspace, 201, Some("Draft goal reached"));
    workspace
        .project
        .targets
        .as_mut()
        .unwrap()
        .target_options
        .show_overrun = false;
    check(&mut workspace, 201, None);
    check(&mut workspace, 220, None);
    check(&mut workspace, 190, Some("Draft is under goal"));
    workspace
        .project
        .targets
        .as_mut()
        .unwrap()
        .target_options
        .notify = false;
    check(&mut workspace, 190, None);
    check(&mut workspace, 220, None);
    check(&mut workspace, 190, None);
}

#[cfg(target_os = "macos")]
#[test]
fn dto_t03_persist_settings_switch_units_and_recount_pages() {
    let ctx = egui::Context::default();
    let mut workspace = workspace();
    text(&mut workspace, "word ".repeat(251));
    workspace.recount_text_targets_with_notification(&ctx, |_| panic!("Initial count"));
    workspace
        .project
        .targets
        .as_mut()
        .unwrap()
        .target_options
        .show_overrun = false;
    let stored = serde_json::to_vec(&workspace.project).unwrap();
    let project: Project = serde_json::from_slice(&stored).unwrap();
    workspace.load(project, "overrun-test.scribbler".into());
    let progress = workspace.project.targets.as_mut().unwrap();
    assert!(!progress.target_options.show_overrun);
    assert_eq!(progress.target_options.overrun, 50);
    progress.target_options.show_overrun = true;
    let goal = progress.writing_goal.unwrap();
    assert!(panel_overrun(goal, &progress.target_options, 251).is_some());
    workspace.recount_text_targets_with_notification(&ctx, |_| panic!("Settings change"));
    for unit in [Unit::Words, Unit::Characters] {
        let progress = workspace.project.targets.as_mut().unwrap();
        progress.writing_goal = Some(Goal { amount: 200, unit });
        let draft = toolbar_indicator(
            progress.writing_goal.unwrap(),
            251,
            Some(&progress.target_options),
        );
        let session = toolbar_indicator(goal, 175, None);
        assert_eq!(toolbar_slots(draft, None), [None, draft]);
        assert_eq!(toolbar_slots(draft, session), [draft, session]);
        let output = ctx.run_ui(RawInput::default(), |ui| {
            allowance_controls(
                ui,
                &mut workspace.project.targets.as_mut().unwrap().target_options,
                unit,
                workspace.project.id,
            );
        });
        let label = format!("Allowance ({})", unit_label(unit));
        assert!(
            output
                .shapes
                .iter()
                .any(|shape| has_text(&shape.shape, &label))
        );
    }
    text(&mut workspace, "first".into());
    let progress = workspace.project.targets.as_mut().unwrap();
    progress.writing_goal = Some(Goal {
        amount: 2,
        unit: Unit::Pages,
    });
    progress.target_options.overrun = 1;
    assert_eq!(
        toolbar_indicator(
            progress.writing_goal.unwrap(),
            4,
            Some(&progress.target_options)
        ),
        None
    );
    workspace.show_targets = true;
    assert_eq!(measure_pages(&mut workspace, &ctx, false), None);
    assert_eq!(workspace.draft_page_count(), Some(1));
    for (count, expected) in [
        (2, Some("Draft goal reached")),
        (3, None),
        (4, Some("Draft overrun")),
        (3, Some("Draft is back within range")),
        (1, Some("Draft is under goal")),
    ] {
        let page_break = scribbler::print::MANUSCRIPT_PAGE_BREAK;
        text(
            &mut workspace,
            std::iter::repeat_n("page", count)
                .collect::<Vec<_>>()
                .join(page_break),
        );
        let request = measure_pages(&mut workspace, &ctx, true);
        assert_eq!(workspace.draft_page_count(), Some(count as u64));
        assert_eq!(
            request,
            expected.map(|message| format!("{message}. {count} pages."))
        );
    }
}

#[test]
fn dto_t04_invalid_inputs_and_absent_goal() {
    let mut workspace = workspace();
    let mut progress = workspace.project.targets.take().unwrap();
    let ctx = egui::Context::default();
    for input in ["", "-1", "1.5", "18446744073709551616", "0"] {
        let _ = ctx.run_ui(RawInput::default(), |ui| {
            let id = ui.id().with(("draft-allowance", workspace.project.id));
            ui.data_mut(|data| data.insert_temp(id, input.to_string()));
            ui.memory_mut(|memory| memory.request_focus(id.with("edit")));
            allowance_controls(
                ui,
                &mut progress.target_options,
                Unit::Words,
                workspace.project.id,
            );
        });
        let frame = ctx.run_ui(
            RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..RawInput::default()
            },
            |ui| {
                allowance_controls(
                    ui,
                    &mut progress.target_options,
                    Unit::Words,
                    workspace.project.id,
                );
            },
        );
        let valid = input == "0";
        let error = "Enter a nonnegative whole number up to 18,446,744,073,709,551,615.";
        assert_eq!(
            frame
                .shapes
                .iter()
                .any(|shape| has_text(&shape.shape, error)),
            !valid
        );
        workspace.project.targets = Some(progress);
        let stored = serde_json::to_vec(&workspace.project).unwrap();
        let mut reopened: Project = serde_json::from_slice(&stored).unwrap();
        progress = reopened.targets.take().unwrap();
        assert_eq!(progress.target_options.overrun, if valid { 0 } else { 50 });
    }
    progress.target_options.overrun = 50;
    let goal = progress.writing_goal.unwrap();
    let zero = Goal { amount: 0, ..goal };
    assert_eq!(panel_overrun(zero, &progress.target_options, 251), None);
    assert_eq!(toolbar_overrun(zero, &progress.target_options, 251), None);
    assert_eq!(crossing(zero, &progress.target_options, 199, 251), None);
    assert!(panel_overrun(goal, &progress.target_options, 251).is_some());
    let ctx = egui::Context::default();
    progress.writing_goal = None;
    workspace.project.targets = Some(progress);
    workspace.recount_text_targets_with_notification(&ctx, |_| panic!("No goal"));
    text(&mut workspace, "word ".repeat(251));
    workspace.recount_text_targets_with_notification(&ctx, |_| panic!("No goal"));
    let options = &mut workspace.project.targets.as_mut().unwrap().target_options;
    assert!(apply_allowance(options, "18446744073709551615"));
    assert_eq!(panel_overrun(goal, options, u64::MAX), None);
    assert!(apply_allowance(options, "0"));
    let stored = serde_json::to_value(&workspace.project).unwrap();
    let reopened: Project = serde_json::from_value(stored).unwrap();
    assert_eq!(reopened.targets.unwrap().target_options.overrun, 0);

    let mut old = serde_json::to_value(workspace.project.targets.unwrap()).unwrap();
    old.as_object_mut().unwrap().remove("target_options");
    let old: scribbler::progress::WritingProgress = serde_json::from_value(old).unwrap();
    assert!(!old.target_options.show_overrun);
    assert_eq!(old.target_options.overrun, 0);
}

#[cfg(target_os = "macos")]
fn measure_pages(workspace: &mut Workspace, ctx: &egui::Context, explicit: bool) -> Option<String> {
    let mut request = None;
    workspace.refresh_draft_page_count(ctx, explicit, |message| request = Some(message));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while workspace.draft_recounts.pages.pending.is_some() {
        assert!(
            std::time::Instant::now() < deadline,
            "page measurement timed out"
        );
        thread::sleep(Duration::from_millis(1));
        workspace.refresh_draft_page_count(ctx, false, |message| request = Some(message));
    }
    assert_eq!(workspace.draft_recounts.pages.error, None);
    request
}

#[cfg(target_os = "macos")]
fn page_workspace() -> Workspace {
    let mut workspace = workspace();
    workspace.compile_settings.format = scribbler::compile::CompileFormat::Pdf;
    workspace.project.targets.as_mut().unwrap().writing_goal = Some(Goal {
        amount: 2,
        unit: Unit::Pages,
    });
    workspace.show_targets = true;
    workspace
}

#[cfg(target_os = "macos")]
#[test]
fn dpg_t01_refresh_stale_results_and_notifications() {
    let mut workspace = page_workspace();
    let ctx = egui::Context::default();
    text(&mut workspace, "One page.".into());
    let _ = ctx.run_ui(RawInput::default(), |ui| {
        workspace.targets_dialog(ui.ctx(), true)
    });
    assert!(workspace.draft_recounts.pages.pending.is_some());
    assert_eq!(measure_pages(&mut workspace, &ctx, false), None);
    assert_eq!(workspace.draft_page_count(), Some(1));
    assert_eq!(primary_fraction(1, 2), 0.5);
    let body = format!(
        "One page.{}Second page.",
        scribbler::print::MANUSCRIPT_PAGE_BREAK
    );
    text(&mut workspace, body);
    workspace.edited();
    let path = std::env::temp_dir().join(format!("draft-page-stale-{}.scribbler", Uuid::new_v4()));
    assert!(workspace.save_project_at(path.clone(), false, false));
    std::fs::remove_file(path).unwrap();
    assert_eq!(measure_pages(&mut workspace, &ctx, false), None);
    assert_eq!(workspace.draft_page_count(), Some(1));
    assert_eq!(
        measure_pages(&mut workspace, &ctx, true).as_deref(),
        Some("Draft goal reached. 2 pages.")
    );
    assert_eq!(workspace.draft_page_count(), Some(2));
    assert_eq!(measure_pages(&mut workspace, &ctx, true), None);
    workspace
        .project
        .targets
        .as_mut()
        .unwrap()
        .writing_goal
        .as_mut()
        .unwrap()
        .unit = Unit::Words;
    let output = ctx.run_ui(RawInput::default(), |ui| {
        workspace.targets_dialog(ui.ctx(), true)
    });
    assert!(
        !output
            .shapes
            .iter()
            .any(|shape| has_text(&shape.shape, "Update"))
    );
    text(&mut workspace, "One again.".into());
    workspace
        .project
        .targets
        .as_mut()
        .unwrap()
        .writing_goal
        .as_mut()
        .unwrap()
        .unit = Unit::Pages;
    assert_eq!(measure_pages(&mut workspace, &ctx, false), None);
    assert_eq!(workspace.draft_page_count(), Some(1));
    workspace.show_targets = false;
    workspace.refresh_draft_page_count(&ctx, false, |_| panic!("Closed panel"));
    text(
        &mut workspace,
        format!("One.{}Two.", scribbler::print::MANUSCRIPT_PAGE_BREAK),
    );
    workspace.open_writing_targets(std::time::SystemTime::now());
    assert_eq!(measure_pages(&mut workspace, &ctx, false), None);
    assert_eq!(workspace.draft_page_count(), Some(2));
    workspace.prepare_draft_text_count(&ctx);
    assert!(workspace.draft_recounts.text.is_none());
    assert_eq!(primary_fraction(2, 0), 0.0);
}

#[cfg(target_os = "macos")]
#[test]
fn dpg_t01_open_panel_allows_binder_selection_editor_input_and_save() {
    use egui::{Event, Id, Key, Modifiers, PointerButton, pos2, vec2};

    let mut workspace = page_workspace();
    workspace.startup = false;
    let document = workspace.selected.unwrap();
    workspace.project.get_mut(document).unwrap().title = "First scene".into();
    text(&mut workspace, "One page.".into());
    let mut second = crate::Item::new("Second scene", crate::Kind::Text);
    let second_document = second.id;
    second.text = "Second scene body.".into();
    workspace.project.items[0].children.push(second);
    let path = std::env::temp_dir().join(format!(
        "draft-page-editor-{}.scribbler",
        uuid::Uuid::new_v4()
    ));
    workspace.project.write_new(&path).unwrap();
    workspace.path = Some(path.clone());
    workspace.saved = workspace.project.clone();

    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    let mut render = |workspace: &mut Workspace, events| {
        ctx.run_ui(
            RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    pos2(0.0, 0.0),
                    vec2(1280.0, 900.0),
                )),
                events,
                ..Default::default()
            },
            |ui| eframe::App::ui(workspace, ui, &mut frame),
        )
    };
    let _ = render(&mut workspace, vec![]);
    assert_eq!(measure_pages(&mut workspace, &ctx, false), None);
    let initial = workspace.draft_page_count().unwrap();
    let output = render(&mut workspace, vec![]);
    let label_position = |label| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("label visible")
    };
    fn click(
        render: &mut impl FnMut(&mut Workspace, Vec<Event>) -> egui::FullOutput,
        workspace: &mut Workspace,
        position: egui::Pos2,
    ) {
        for pressed in [true, false] {
            let _ = render(
                workspace,
                vec![
                    Event::PointerMoved(position),
                    Event::PointerButton {
                        pos: position,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
    }
    click(&mut render, &mut workspace, label_position("Second scene"));
    assert_eq!(workspace.selected, Some(second_document));
    ctx.memory_mut(|memory| memory.request_focus(Id::new(("body", second_document, false))));
    let input = "Added while Writing Targets stays open.";
    let _ = render(
        &mut workspace,
        vec![
            Event::Text(input.into()),
            Event::Key {
                key: Key::S,
                physical_key: Some(Key::S),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            },
        ],
    );
    let saved = Project::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert!(saved.get(second_document).unwrap().text.contains(input));
    assert!(workspace.show_targets);
    assert_eq!(workspace.draft_page_count(), Some(initial));

    workspace.pending = Some(crate::Action::CloseProject);
    click(&mut render, &mut workspace, label_position("First scene"));
    assert_eq!(workspace.selected, Some(second_document));
    click(&mut render, &mut workspace, label_position("Update"));
    assert!(workspace.draft_recounts.pages.pending.is_none());

    workspace.pending = None;
    workspace.refresh_draft_page_count(&ctx, true, |_| panic!("Update still pending"));
    assert!(workspace.draft_recounts.pages.pending.is_some());
    assert!(workspace.close_project(&ctx, ctx.viewport_id()));
    assert!(!workspace.show_targets);
    assert_eq!(workspace.draft_page_count(), None);
    assert!(workspace.draft_recounts.pages.pending.is_none());
}

#[cfg(target_os = "macos")]
#[test]
fn dpg_t02_scope_and_eligibility_controls() {
    use scribbler::{
        compile::{CompileInclusion::*, SectionLayout},
        project::{Item, Kind},
    };
    let mut workspace = page_workspace();
    let ctx = egui::Context::default();
    let draft = workspace.draft_scope().unwrap().id;
    let mut groups = Vec::new();
    let mut last_document = None;
    for (index, lengths) in [[1, 2], [3, 4]].into_iter().enumerate() {
        let mut group = Item::new(format!("Group {index}"), Kind::Folder);
        workspace
            .compile_settings
            .section_layouts
            .insert(group.id, SectionLayout::Text);
        groups.push(group.id);
        for (index, pages) in lengths.into_iter().enumerate() {
            let mut item = Item::new("Document", Kind::Text);
            item.included = index == 0;
            item.text = std::iter::repeat_n("body", pages)
                .collect::<Vec<_>>()
                .join(scribbler::print::MANUSCRIPT_PAGE_BREAK);
            last_document = Some(item.id);
            workspace
                .compile_settings
                .section_layouts
                .insert(item.id, SectionLayout::Text);
            group.children.push(item);
        }
        assert!(workspace.project.insert(group, draft, None));
    }
    workspace.compile_settings.scope = Some(groups[0]);
    for (group_only, expected) in [(true, [1, 2, 2]), (false, [3, 5, 7])] {
        workspace
            .project
            .targets
            .as_mut()
            .unwrap()
            .target_options
            .current_compile_group_only = group_only;
        for (mode, expected) in [Included, Excluded, All].into_iter().zip(expected) {
            let old = workspace.draft_page_count();
            workspace.compile_settings.inclusion = mode;
            measure_pages(&mut workspace, &ctx, false);
            if old.is_some() {
                assert_eq!(workspace.draft_page_count(), old);
            }
            measure_pages(&mut workspace, &ctx, true);
            assert_eq!(
                workspace.draft_page_count(),
                Some(expected),
                "{group_only} {mode:?}"
            );
        }
    }
    workspace.project.targets.as_mut().unwrap().scope = Scope::IncludedWriting;
    measure_pages(&mut workspace, &ctx, true);
    assert_eq!(workspace.draft_page_count(), Some(7));
    workspace
        .project
        .targets
        .as_mut()
        .unwrap()
        .target_options
        .current_compile_group_only = true;
    workspace.compile_settings.scope = None;
    measure_pages(&mut workspace, &ctx, true);
    assert_eq!(workspace.draft_page_count(), Some(7));

    // Evidence fixtures for configured matter, explicit section suppression and unsupported
    // dynamic scopes. Record observed counts without asserting compatibility with another app.
    workspace.compile_settings.front = Some(groups[1]);
    measure_pages(&mut workspace, &ctx, true);
    eprintln!(
        "front matter configured: {:?}",
        workspace.draft_page_count()
    );
    workspace.compile_settings.front = None;
    workspace.compile_settings.back = Some(groups[1]);
    measure_pages(&mut workspace, &ctx, true);
    eprintln!("back matter configured: {:?}", workspace.draft_page_count());
    workspace.compile_settings.back = None;
    workspace
        .compile_settings
        .section_layouts
        .insert(last_document.unwrap(), SectionLayout::Synopsis);
    measure_pages(&mut workspace, &ctx, true);
    eprintln!(
        "section body suppressed: {:?}",
        workspace.draft_page_count()
    );
    let research = workspace
        .project
        .items
        .iter()
        .find(|item| item.kind == Kind::Research)
        .unwrap()
        .id;
    workspace.compile_settings.scope = Some(research);
    measure_pages(&mut workspace, &ctx, true);
    eprintln!(
        "non-Draft scope fallback: {:?}",
        workspace.draft_page_count()
    );
}

#[cfg(target_os = "macos")]
#[test]
fn dpg_t03_geometry_and_reopening() {
    use scribbler::print::{MANUSCRIPT_PAGE_BREAK, Paper};
    let ctx = egui::Context::default();
    let mut workspace = page_workspace();
    text(
        &mut workspace,
        format!(
            "{}{MANUSCRIPT_PAGE_BREAK}Ending.",
            "A long and varied sentence for wrapping. ".repeat(130)
        ),
    );
    measure_pages(&mut workspace, &ctx, false);
    let saved_paper = workspace.draft_page_count().unwrap();
    assert!(saved_paper >= 2);
    workspace.project.direct_page_layout.paper = Paper::PaperbackFiveByEight;
    workspace.project.direct_page_layout.margin_points = 100;
    workspace.compile_settings.use_project_page_setup = true;
    measure_pages(&mut workspace, &ctx, true);
    let project_paper = workspace.draft_page_count().unwrap();
    assert!(project_paper > saved_paper);
    workspace.preferences.default_text_zoom = 180;
    workspace.preferences.page_view.compile_dimensions = true;
    workspace.preferences.page_view.new_project.enabled = true;
    workspace.preferences.page_view.new_project.facing = true;
    measure_pages(&mut workspace, &ctx, true);
    assert_eq!(workspace.draft_page_count(), Some(project_paper));
    let progress = workspace.project.targets.as_mut().unwrap();
    progress.scope = Scope::IncludedWriting;
    progress.target_options.current_compile_group_only = true;
    let expected_goal = progress.writing_goal;
    workspace.save_compile_settings();
    let path = std::env::temp_dir().join(format!("draft-page-goal-{}.scribbler", Uuid::new_v4()));
    workspace.project.write(&path).unwrap();
    workspace.load(Project::read(&path).unwrap(), path.clone());
    std::fs::remove_file(path).unwrap();
    assert_eq!(workspace.draft_page_count(), None);
    let progress = workspace.project.targets.as_ref().unwrap();
    assert_eq!(progress.writing_goal, expected_goal);
    assert_eq!(progress.scope, Scope::IncludedWriting);
    assert!(progress.target_options.current_compile_group_only);
    assert!(workspace.compile_settings.use_project_page_setup);
    workspace.open_writing_targets(std::time::SystemTime::now());
    assert_eq!(measure_pages(&mut workspace, &ctx, false), None);
    assert_eq!(workspace.draft_page_count(), Some(project_paper));
}

#[cfg(target_os = "macos")]
#[test]
fn dpg_t04_empty_failed_and_interrupted_measurements() {
    let ctx = egui::Context::default();
    let mut workspace = page_workspace();
    let body = format!("One.{}Two.", scribbler::print::MANUSCRIPT_PAGE_BREAK);
    text(&mut workspace, body.clone());
    measure_pages(&mut workspace, &ctx, false);
    text(&mut workspace, String::new());
    assert_eq!(
        measure_pages(&mut workspace, &ctx, true).as_deref(),
        Some("Draft is under goal. 0 pages.")
    );
    assert_eq!(workspace.draft_page_count(), Some(0));
    text(&mut workspace, body.clone());
    let fail = |workspace: &mut Workspace| {
        let (send, result) = mpsc::channel();
        workspace.draft_recounts.pages.pending = Some(PageMeasurement {
            explicit: true,
            result,
        });
        let native_error = scribbler::print::count_compiled_pages(
            "body",
            &[scribbler::print::Footnote {
                offset: 99,
                number: 1,
                body: "invalid reference".into(),
            }],
            &[],
            &scribbler::print::PageLayout::default(),
        )
        .unwrap_err();
        send.send(Err(native_error)).unwrap();
        workspace.refresh_draft_page_count(&ctx, false, |_| panic!("Failed measurement"));
        assert!(workspace.draft_recounts.pages.pending.is_none());
        assert!(
            workspace
                .draft_recounts
                .pages
                .error
                .as_deref()
                .unwrap()
                .contains("Check Compile settings")
        );
    };
    fail(&mut workspace);
    assert_eq!(workspace.draft_page_count(), Some(0));
    workspace.refresh_draft_page_count(&ctx, true, |_| panic!("Measurement still pending"));
    assert!(workspace.draft_recounts.pages.pending.is_some());
    workspace.show_targets = false;
    workspace.refresh_draft_page_count(&ctx, false, |_| panic!("Interrupted measurement"));
    assert_eq!(workspace.draft_page_count(), Some(0));
    assert!(workspace.draft_recounts.pages.pending.is_none());
    workspace.open_writing_targets(std::time::SystemTime::now());
    assert_eq!(measure_pages(&mut workspace, &ctx, false), None);
    assert_eq!(workspace.draft_page_count(), Some(2));
    assert_eq!(
        workspace
            .project
            .get(workspace.selected.unwrap())
            .unwrap()
            .text,
        body
    );
    assert!(workspace.path.is_none());

    let mut fresh = page_workspace();
    fail(&mut fresh);
    assert_eq!(fresh.draft_page_count(), None);
}
