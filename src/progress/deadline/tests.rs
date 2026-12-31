use super::*;
use crate::progress::Scope;
use time::macros::{datetime, offset};
use uuid::Uuid;

const NOW: OffsetDateTime = datetime!(2026-12-14 12:00 UTC);

fn utc(_: OffsetDateTime) -> UtcOffset {
    UtcOffset::UTC
}

fn progress() -> WritingProgress {
    let mut progress = WritingProgress::started_at(NOW.into());
    progress.scope = Scope::IncludedWriting;
    progress.writing_goal = Some(Goal {
        amount: 100,
        unit: Unit::Words,
    });
    progress.target_options.deadline_enabled = true;
    progress.target_options.determined_from_deadline = true;
    assert!(progress.target_options.set_deadline_date("2026-12-18"));
    progress
}

fn calculate(progress: &mut WritingProgress, words: i64, characters: i64) -> u64 {
    progress.recalculate_session_goal_with_offset(Counts { words, characters }, NOW, &utc);
    progress.effective_session_goal().unwrap().amount
}

#[test]
fn dsg_t02_weekday_date_and_dst_boundaries() {
    let mut progress = progress();
    let options = &mut progress.target_options;
    options.determined_from_deadline = false;
    assert!(options.set_deadline_date("2026-12-17"));
    let days = |options: &TargetOptions| options.days_left_with_offset(NOW, &utc);
    for selection in [None, Some(vec![]), Some((1..=7).collect())] {
        options.writing_days = selection;
        assert_eq!(days(options), Some(3));
    }
    options.writing_days = Some(vec![3]);
    assert_eq!(days(options), Some(2));
    options.can_write_on_deadline_date = true;
    assert_eq!(days(options), Some(2));
    for deadline in ["2026-12-14", "2026-12-13"] {
        assert!(options.set_deadline_date(deadline));
        options.can_write_on_deadline_date = false;
        assert_eq!(days(options), Some(0));
        options.can_write_on_deadline_date = true;
        assert_eq!(days(options), Some(1));
    }
    assert!(options.set_deadline_date("2026-03-09"));
    options.can_write_on_deadline_date = false;
    options.writing_days = None;
    let spring = datetime!(2026-03-08 12:00 UTC);
    let eastern = |instant| {
        if instant < datetime!(2026-03-08 07:00 UTC) {
            offset!(-5)
        } else {
            offset!(-4)
        }
    };
    assert_eq!(options.days_left_with_offset(spring, &eastern), Some(0));
    options.determined_from_deadline = true;
    progress.recalculate_session_goal_with_offset(
        Counts {
            words: 48,
            characters: 0,
        },
        spring,
        &eastern,
    );
    assert_eq!(progress.effective_session_goal().unwrap().amount, 52);
    for deadline in ["2026-03-08", "2026-03-07"] {
        assert!(progress.target_options.set_deadline_date(deadline));
        for write_on_deadline in [false, true] {
            progress.target_options.can_write_on_deadline_date = write_on_deadline;
            progress.recalculate_session_goal_with_offset(
                Counts {
                    words: 48,
                    characters: 0,
                },
                spring,
                &eastern,
            );
            assert_eq!(progress.effective_session_goal().unwrap().amount, 52);
        }
    }
}

#[test]
fn dsg_t03_manual_reset_rounding_negative_and_overflow() {
    let mut progress = progress();
    progress.finish_session(NOW.into());
    let history = progress.history.clone();
    progress.current_session.counts.words = 7;
    assert_eq!(calculate(&mut progress, 48, 0), 14);
    progress.reset_session_count();
    assert_eq!(calculate(&mut progress, 48, 0), 13);
    assert_eq!(progress.history, history);
    let draft = super::super::Document {
        id: Uuid::new_v4(),
        text: "one two three four five",
        is_in_writing: true,
        included: true,
    };
    progress.record_edit(&draft, &super::super::Document { text: "", ..draft });
    assert_eq!(calculate(&mut progress, 48, 0), 11);
    assert_eq!(calculate(&mut progress, 96, 0), 0);
    assert_eq!(calculate(&mut progress, 95, 0), 0);
    progress.current_session.counts.words = i64::MAX;
    progress.writing_goal.as_mut().unwrap().amount = u64::MAX;
    progress.target_options.set_deadline_date("2026-12-14");
    assert_eq!(calculate(&mut progress, 0, 0), u64::MAX);
}

#[test]
fn dsg_t04_manual_fallback_persistence_and_guard() {
    let mut progress = progress();
    let fallback = Goal {
        amount: 37,
        unit: Unit::Characters,
    };
    progress.session_goal = Some(fallback);
    progress.target_options.writing_days = Some(vec![2, 6]);
    progress.current_session.counts.words = 5;
    progress.finish_session(NOW.into());
    progress.current_session.counts.words = 7;
    assert_eq!(calculate(&mut progress, 48, 0), 59);
    let mut reopened: WritingProgress =
        serde_json::from_slice(&serde_json::to_vec(&progress).unwrap()).unwrap();
    assert!(reopened.can_calculate_session_goal());
    assert_eq!(calculate(&mut reopened, 48, 0), 59);
    assert_eq!(reopened.effective_session_goal().unwrap().unit, Unit::Words);
    reopened.writing_goal.as_mut().unwrap().unit = Unit::Pages;
    assert_eq!(calculate(&mut reopened, 48, 0), 37);
    assert!(!reopened.can_calculate_session_goal());
    assert!(!reopened.target_options.determined_from_deadline);
    assert_eq!(reopened.effective_session_goal(), Some(fallback));
    let updated = Goal {
        amount: 23,
        unit: Unit::Words,
    };
    reopened.session_goal = Some(updated);
    reopened.writing_goal.as_mut().unwrap().unit = Unit::Words;
    assert_eq!(calculate(&mut reopened, 48, 0), 23);
    reopened.target_options.determined_from_deadline = true;
    assert_eq!(calculate(&mut reopened, 48, 0), 59);
    reopened.target_options.deadline_enabled = false;
    assert_eq!(calculate(&mut reopened, 48, 0), 23);
    assert!(!reopened.target_options.set_deadline_date("2026-02-30"));
    assert_eq!(
        reopened.target_options.deadline.as_deref(),
        Some("2026-12-18")
    );
    let stored = serde_json::to_vec(&reopened).unwrap();
    let saved: WritingProgress = serde_json::from_slice(&stored).unwrap();
    assert_eq!(saved.effective_session_goal(), Some(updated));
    assert_eq!(saved.current_session, progress.current_session);
    assert_eq!(saved.history, progress.history);
    assert_eq!(saved.target_options.writing_days, Some(vec![2, 6]));
    assert!(!saved.target_options.deadline_enabled);
}
