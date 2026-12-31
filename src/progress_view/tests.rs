use super::*;
use crate::{Id, Item, Modifiers, Project};
use eframe::egui::{Event, Key, RawInput};
use scribbler::progress::WritingProgress;
use uuid::Uuid;

struct Fixture {
    workspace: Workspace,
    ctx: egui::Context,
    included: Uuid,
    excluded: Uuid,
    research: Uuid,
}

impl Fixture {
    fn new() -> Self {
        let mut workspace = Workspace::blank();
        let included = workspace.selected.unwrap();
        workspace.project.get_mut(included).unwrap().text.clear();
        let mut excluded = Item::new("Excluded", Kind::Text);
        excluded.included = false;
        let excluded_id = excluded.id;
        workspace.project.items[0].children.push(excluded);
        let research = Item::new("Elsewhere", Kind::Text);
        let research_id = research.id;
        workspace
            .project
            .items
            .iter_mut()
            .find(|item| item.kind == Kind::Research)
            .unwrap()
            .children
            .push(research);
        let progress = workspace
            .project
            .targets
            .get_or_insert_with(Default::default);
        progress.session_goal = Some(Goal {
            amount: 100,
            unit: Unit::Words,
        });
        progress.scope = Scope::IncludedWriting;
        progress.count_anywhere = false;
        progress.reset_session_count();
        Self {
            workspace,
            ctx: egui::Context::default(),
            included,
            excluded: excluded_id,
            research: research_id,
        }
    }

    fn progress(&self) -> &WritingProgress {
        self.workspace.project.targets.as_ref().unwrap()
    }

    fn progress_mut(&mut self) -> &mut WritingProgress {
        self.workspace.project.targets.as_mut().unwrap()
    }

    fn session(&self) -> Counts {
        self.progress().current_session.counts
    }

    fn displayed_draft(&self) -> Counts {
        self.progress()
            .statistics(&self.workspace.writing_target_documents())
            .writing
    }

    fn edit(&mut self, id: Uuid, events: Vec<Event>) {
        let _ = self.ctx.run_ui(RawInput::default(), |ui| {
            self.workspace.edit_text_item(ui, id, false);
        });
        let body = Id::new(("body", id, false));
        self.ctx.memory_mut(|memory| memory.request_focus(body));
        let input = RawInput {
            events,
            ..Default::default()
        };
        let _ = self.ctx.run_ui(input, |ui| {
            self.workspace.edit_text_item(ui, id, false);
        });
    }

    fn insert(&mut self, id: Uuid, text: &str) {
        self.edit(
            id,
            vec![key(Key::End, Modifiers::NONE), Event::Text(text.into())],
        );
    }

    fn select_all_edit(&mut self, id: Uuid, event: Event) {
        self.edit(id, vec![key(Key::A, Modifiers::COMMAND), event]);
    }

    fn daily_words(&self) -> (i64, i64) {
        self.progress()
            .daily_history
            .values()
            .fold((0, 0), |(draft, elsewhere), day| {
                (draft + day.draft.words, elsewhere + day.elsewhere.words)
            })
    }

    fn draft_only_edits(&mut self) {
        self.insert(self.included, "one two");
        assert_eq!(self.session().words, 2);
        self.insert(self.excluded, "one two");
        assert_eq!(self.session().words, 2);
        self.insert(self.research, "one two");
        assert_eq!(self.session().words, 2);

        let folder = Item::new("Compile group", Kind::Folder);
        let folder_id = folder.id;
        self.workspace.project.items[0].children.push(folder);
        self.workspace.compile_settings.scope = Some(folder_id);
        assert_eq!(self.workspace.draft_scope().unwrap().id, folder_id);
        self.insert(self.included, " three");
        assert_eq!(self.session().words, 3);
        assert_eq!(self.daily_words(), (3, 4));
    }
}

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers,
    }
}

#[test]
fn wss_t01_draft_eligibility_and_compile_group_independence() {
    Fixture::new().draft_only_edits();
}

#[test]
fn wss_t02_switch_scope_and_reopen() {
    let mut fixture = Fixture::new();
    fixture.draft_only_edits();
    let draft_before = fixture.displayed_draft();
    let session_before = fixture.session();
    fixture.progress_mut().count_anywhere = true;
    assert_eq!(fixture.session(), session_before);
    assert_eq!(fixture.displayed_draft(), draft_before);
    fixture.insert(fixture.excluded, " three");
    assert_eq!(fixture.session().words, session_before.words + 1);
    fixture.insert(fixture.research, " three");
    assert_eq!(fixture.session().words, session_before.words + 2);
    assert_eq!(fixture.displayed_draft(), draft_before);
    assert_eq!(fixture.daily_words(), (3, 6));

    let path = std::env::temp_dir().join(format!("scribbler-session-{}.scribbler", Uuid::new_v4()));
    fixture.workspace.project.write_new(&path).unwrap();
    let reopened = Project::read(&path);
    std::fs::remove_file(path).unwrap();
    fixture.workspace.project = reopened.unwrap();
    assert!(fixture.progress().count_anywhere);
    assert_eq!(fixture.daily_words(), (3, 6));
    let reopened_words = fixture.session().words;
    fixture.insert(fixture.research, " four");
    assert_eq!(fixture.session().words, reopened_words + 1);
    assert_eq!(fixture.daily_words(), (3, 7));
}

#[test]
fn wss_t03_signed_deltas_independent_clamping_and_reset() {
    let mut fixture = Fixture::new();
    let id = fixture.included;
    fixture.workspace.project.get_mut(id).unwrap().text = "one two three".into();
    fixture.progress_mut().set_allow_negatives(true);
    fixture.progress_mut().reset_session_count();
    fixture.select_all_edit(id, Event::Text("one two".into()));
    assert_eq!(
        fixture.session(),
        Counts {
            words: -1,
            characters: -6
        }
    );

    fixture.progress_mut().set_allow_negatives(false);
    assert_eq!(fixture.session(), Counts::default());
    fixture.select_all_edit(id, key(Key::Backspace, Modifiers::NONE));
    assert_eq!(fixture.session(), Counts::default());
    fixture.insert(id, "a verbose word");
    assert_eq!(
        fixture.session(),
        Counts {
            words: 3,
            characters: 14
        }
    );
    fixture.progress_mut().reset_session_count();
    fixture.select_all_edit(id, Event::Text("a b c d e".into()));
    assert_eq!(
        fixture.session(),
        Counts {
            words: 2,
            characters: 0
        }
    );
    fixture.select_all_edit(id, Event::Text("long adjective".into()));
    assert_eq!(
        fixture.session(),
        Counts {
            words: 0,
            characters: 5
        }
    );
    fixture.insert(id, " again");
    assert_eq!(
        fixture.session(),
        Counts {
            words: 1,
            characters: 11
        }
    );
    let history = fixture.progress().daily_history.clone();
    fixture.progress_mut().reset_session_count();
    assert_eq!(fixture.session(), Counts::default());
    assert_eq!(fixture.progress().daily_history, history);
}

#[test]
fn wsr_t01_idle_workspace_rollover_with_closed_targets_panel() {
    use std::time::{Duration, SystemTime};

    let mut fixture = Fixture::new();
    let id = fixture.included;
    fixture.workspace.startup = false;
    fixture.edit(id, vec![Event::Text("Existing draft".into())]);
    let counts = fixture.session();
    assert!(counts.words > 0 && counts.characters > 0);
    let draft = fixture.displayed_draft();
    let history = fixture.progress().daily_history.clone();
    let now = SystemTime::now();
    fixture.progress_mut().configure_session_reset(
        ResetPolicy::ScheduledTime,
        Some(0),
        now - Duration::from_secs(2 * 86400),
    );
    fixture.workspace.show_targets = false;
    fixture.workspace.tick_session_reset(&fixture.ctx, now);
    fixture.workspace.show_targets = true;
    assert_eq!(fixture.session(), Counts::default());
    assert_eq!(fixture.displayed_draft(), draft);
    assert_eq!(fixture.progress().daily_history, history);

    fixture.edit(id, vec![Event::Text(" extra".into())]);
    assert_eq!(
        fixture.session(),
        Counts {
            words: 1,
            characters: 6
        }
    );
    assert_eq!(
        fixture
            .progress()
            .daily_history
            .values()
            .map(|day| day.draft.words)
            .sum::<i64>(),
        history.values().map(|day| day.draft.words).sum::<i64>() + 1
    );
}

#[test]
fn wsr_t02_requests_only_one_notification_when_enabled_with_positive_goal() {
    use std::time::{Duration, SystemTime};

    let now = SystemTime::now();
    for (notify, goal, expected) in [(true, 100, 1), (false, 100, 0), (true, 0, 0)] {
        let mut fixture = Fixture::new();
        fixture.workspace.startup = false;
        let progress = fixture.progress_mut();
        progress.target_options.notify = notify;
        progress.session_goal.as_mut().unwrap().amount = goal;
        progress.current_session.counts = Counts {
            words: 4,
            characters: 16,
        };
        progress.configure_session_reset(
            ResetPolicy::ScheduledTime,
            Some(0),
            now - Duration::from_secs(3 * 86400),
        );
        let mut requests = 0;
        for _ in 0..2 {
            // The simulated platform counts requests and never delivers the notification.
            fixture
                .workspace
                .tick_session_reset_with_notification(&fixture.ctx, now, || requests += 1);
        }
        assert_eq!(requests, expected);
        assert_eq!(fixture.session(), Counts::default());
    }
}

#[test]
fn deadline_goal_cache_does_not_trigger_a_disk_conflict() {
    let mut fixture = Fixture::new();
    let progress = fixture.progress_mut();
    progress.writing_goal = Some(Goal {
        amount: 100,
        unit: Unit::Words,
    });
    progress.target_options.deadline_enabled = true;
    progress.target_options.determined_from_deadline = true;
    assert!(progress.target_options.set_deadline_date("2020-01-01"));
    fixture
        .workspace
        .recalculate_session_goal(SystemTime::now());
    assert_eq!(
        fixture.progress().effective_session_goal().unwrap().amount,
        100
    );

    let path = std::env::temp_dir().join(format!("scribbler-deadline-{}.scribbler", Uuid::new_v4()));
    assert!(fixture.workspace.save_project_at(path.clone(), true, false));
    fixture.progress_mut().session_goal.as_mut().unwrap().amount = 37;
    assert!(
        fixture
            .workspace
            .save_project_at(path.clone(), false, false)
    );
    let mut on_disk = Project::read(&path).unwrap();
    assert_eq!(
        on_disk
            .targets
            .as_ref()
            .unwrap()
            .session_goal
            .unwrap()
            .amount,
        37
    );

    on_disk
        .targets
        .as_mut()
        .unwrap()
        .session_goal
        .as_mut()
        .unwrap()
        .amount = 50;
    on_disk.write(&path).unwrap();
    fixture.progress_mut().session_goal.as_mut().unwrap().amount = 75;
    assert!(
        !fixture
            .workspace
            .save_project_at(path.clone(), false, false)
    );
    assert_eq!(
        Project::read(&path)
            .unwrap()
            .targets
            .unwrap()
            .session_goal
            .unwrap()
            .amount,
        50
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn dsg_t03_scheduled_rollover_recalculates_before_notifying() {
    use std::time::Duration;
    use time::macros::datetime;

    let now = datetime!(2026-12-14 20:00 UTC).into();
    let mut fixture = Fixture::new();
    fixture.workspace.startup = false;
    fixture.edit(fixture.included, vec![Event::Text("word ".repeat(48))]);
    let history = fixture.progress().daily_history.clone();
    let progress = fixture.progress_mut();
    progress.writing_goal = Some(Goal {
        amount: 100,
        unit: Unit::Words,
    });
    progress.session_goal.as_mut().unwrap().amount = 0;
    progress.target_options.deadline_enabled = true;
    progress.target_options.determined_from_deadline = true;
    progress.target_options.notify = true;
    assert!(progress.target_options.set_deadline_date("2026-12-18"));
    progress.current_session.counts.words = 7;
    progress.configure_session_reset(
        ResetPolicy::ScheduledTime,
        Some(0),
        now - Duration::from_secs(2 * 86400),
    );
    fixture.workspace.recalculate_session_goal(now);
    assert_eq!(
        fixture.progress().effective_session_goal().unwrap().amount,
        14
    );

    let mut requests = 0;
    fixture
        .workspace
        .tick_session_reset_with_notification(&fixture.ctx, now, || requests += 1);

    assert_eq!(fixture.session(), Counts::default());
    assert_eq!(
        fixture.progress().effective_session_goal().unwrap().amount,
        13
    );
    assert_eq!(fixture.progress().daily_history, history);
    assert_eq!(requests, 1);
}

#[test]
fn dsg_t01_scoped_edit_counts_and_refresh() {
    use time::macros::datetime;
    let now = datetime!(2026-12-14 20:00 UTC).into();
    let mut fixture = Fixture::new();
    let root = &mut fixture.workspace.project.items[0];
    let mut group = Item::new("Compile group", Kind::Folder);
    let group_id = group.id;
    let original = root.children.remove(0);
    group.children.push(original);
    root.children.push(group);
    let mut other = Item::new("Other group", Kind::Folder);
    let other_id = other.id;
    let mut other_document = Item::new("Other draft", Kind::Text);
    other_document.text = "one two".into();
    other.children.push(other_document);
    root.children.push(other);
    fixture.workspace.compile_settings.scope = Some(group_id);
    let draft = fixture.workspace.project.get_mut(fixture.included).unwrap();
    draft.text = "word ".repeat(48);
    let mut excluded = Item::new("Excluded draft", Kind::Text);
    excluded.included = false;
    excluded.text = "excluded".into();
    fixture
        .workspace
        .project
        .get_mut(group_id)
        .unwrap()
        .children
        .push(excluded);
    let progress = fixture.progress_mut();
    progress.writing_goal = Some(Goal {
        amount: 100,
        unit: Unit::Words,
    });
    progress.target_options.current_compile_group_only = true;
    progress.target_options.deadline_enabled = true;
    progress.target_options.determined_from_deadline = true;
    assert!(progress.target_options.set_deadline_date("2026-12-18"));
    progress.target_options.show_overrun = true;
    progress.target_options.overrun = 1000;
    progress.count_anywhere = true;
    progress.current_session.counts.words = 5;

    let goal = |fixture: &Fixture| fixture.progress().effective_session_goal().unwrap();
    let counts = |fixture: &Fixture| {
        fixture
            .workspace
            .scoped_target_statistics(fixture.progress())
    };
    fixture.workspace.show_targets = false;
    fixture.workspace.open_writing_targets(now);
    assert_eq!(counts(&fixture).writing.words, 48);
    assert_eq!(goal(&fixture).amount, 14);
    fixture.insert(fixture.included, &"word ".repeat(10));
    assert_eq!(counts(&fixture).writing.words, 58);
    assert_eq!(counts(&fixture).session.words, 15);
    assert_eq!(goal(&fixture).amount, 14);
    fixture.insert(fixture.research, &"word ".repeat(10));
    assert_eq!(counts(&fixture).writing.words, 58);
    assert_eq!(counts(&fixture).session.words, 25);
    assert_eq!(goal(&fixture).amount, 14);
    fixture.workspace.show_targets = false;
    fixture.workspace.open_writing_targets(now);
    assert_eq!(goal(&fixture).amount, 16);
    fixture.workspace.compile_settings.scope = Some(other_id);
    assert_eq!(counts(&fixture).writing.words, 2);
    assert_eq!(goal(&fixture).amount, 16);
    fixture.workspace.show_targets = false;
    fixture.workspace.open_writing_targets(now);
    assert_eq!(goal(&fixture).amount, 30);

    fixture.progress_mut().writing_goal = Some(Goal {
        amount: 100,
        unit: Unit::Characters,
    });
    assert_eq!(counts(&fixture).writing.characters, 7);
    assert_eq!(counts(&fixture).session.characters, 100);
    fixture.workspace.show_targets = false;
    fixture.workspace.open_writing_targets(now);
    assert_eq!(
        goal(&fixture),
        Goal {
            amount: 48,
            unit: Unit::Characters
        }
    );
    fixture.progress_mut().target_options.overrun = 0;
    fixture.workspace.show_targets = false;
    fixture.workspace.open_writing_targets(now);
    assert_eq!(goal(&fixture).amount, 48);
}

#[test]
fn dsg_t04_read_only_target_panel_and_project_open() {
    fn text_in_shape(shape: &egui::Shape, needle: &str) -> bool {
        match shape {
            egui::Shape::Text(text) => text.galley.job.text.contains(needle),
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| text_in_shape(shape, needle)),
            _ => false,
        }
    }

    let mut fixture = Fixture::new();
    let progress = fixture.progress_mut();
    progress.session_goal = Some(Goal {
        amount: 37,
        unit: Unit::Characters,
    });
    progress.writing_goal = Some(Goal {
        amount: 100,
        unit: Unit::Words,
    });
    progress.target_options.deadline_enabled = true;
    progress.target_options.determined_from_deadline = true;
    progress.target_options.set_deadline_date("2020-01-01");
    let project =
        serde_json::from_slice(&serde_json::to_vec(&fixture.workspace.project).unwrap()).unwrap();
    fixture
        .workspace
        .load(project, "deadline-test.scribbler".into());
    assert_eq!(
        fixture.progress().effective_session_goal().unwrap().amount,
        100
    );
    fixture.workspace.open_writing_targets(SystemTime::now());
    let render = |fixture: &mut Fixture| {
        fixture.ctx.run_ui(RawInput::default(), |ui| {
            fixture.workspace.targets_dialog(ui.ctx(), true);
        })
    };
    let _ = render(&mut fixture);
    let frame = render(&mut fixture);
    let label = |text| {
        frame
            .shapes
            .iter()
            .any(|shape| text_in_shape(&shape.shape, text))
    };
    assert!(label("Goal: 100 words"));
    assert!(!label("37"));
    assert!(label("Days Left: 0"));

    fixture.progress_mut().target_options.deadline_enabled = false;
    let frame = render(&mut fixture);
    assert!(
        frame
            .shapes
            .iter()
            .any(|shape| text_in_shape(&shape.shape, "37"))
    );
}
