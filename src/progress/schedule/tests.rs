use super::*;
use crate::{
    progress::{Counts, Document, Goal, Unit},
    project::Project,
};
use time::macros::{datetime, offset};
use uuid::Uuid;

const COUNTS: Counts = Counts {
    words: 3,
    characters: 12,
};
fn utc(_: OffsetDateTime) -> UtcOffset {
    UtcOffset::UTC
}

fn make_progress(now: OffsetDateTime, minute: u16) -> WritingProgress {
    let mut progress = WritingProgress::started_at(now.into());
    progress.current_session.counts = COUNTS;
    progress.configure_session_reset_with_offset(
        ResetPolicy::ScheduledTime,
        Some(minute),
        now.into(),
        utc,
    );
    progress
}

fn write_word(progress: &mut WritingProgress, now: OffsetDateTime) {
    let previous = Document {
        id: Uuid::new_v4(),
        text: "",
        is_in_writing: true,
        included: true,
    };
    assert!(progress.record_edit_at(
        &previous,
        &Document {
            text: "word",
            ..previous
        },
        now.into(),
        utc
    ));
}

fn round_trip(progress: WritingProgress) -> WritingProgress {
    let mut project = Project::new("Session fixture");
    project.targets = Some(progress);
    let path = std::env::temp_dir().join(format!("scribbler-session-{}.scribbler", Uuid::new_v4()));
    project.write_new_verified(&path).unwrap();
    let loaded = Project::read(&path);
    std::fs::remove_file(path).unwrap();
    loaded.unwrap().targets.unwrap()
}

#[test]
fn wsr_t02_overdue_recovery_and_reopen() {
    let start = datetime!(2025-01-01 08:00 UTC);
    let resume = datetime!(2025-01-03 10:00 UTC);
    for (notify, goal) in [(true, 100), (false, 100), (true, 0)] {
        let mut progress = make_progress(start, 9 * 60);
        progress.target_options.notify = notify;
        progress.session_goal = Some(Goal {
            amount: goal,
            unit: Unit::Words,
        });
        write_word(&mut progress, start);
        let history = progress.daily_history.clone();
        let mut progress = round_trip(progress);
        assert!(progress.check_session_schedule_with_offset(resume.into(), utc));
        assert_eq!(progress.current_session.counts, Counts::default());
        assert!(progress.take_scheduled_rollover());
        assert_eq!(progress.daily_history, history);
        write_word(&mut progress, resume);
        for _ in 0..3 {
            assert!(!progress.check_session_schedule_with_offset(resume.into(), utc));
            assert!(!progress.take_scheduled_rollover());
        }
        let mut progress = round_trip(progress);
        progress.open_session_with_offset(resume.into(), utc);
        assert_eq!(progress.current_session.counts.words, 1);
        assert_eq!(progress.daily_history.len(), 2);
        assert!(!progress.take_scheduled_rollover());

        let mut progress = round_trip(progress);
        progress.open_session_with_offset((resume + Duration::days(1)).into(), utc);
        assert_eq!(progress.current_session.counts, Counts::default());
        assert_eq!(progress.daily_history.len(), 2);
        assert!(progress.take_scheduled_rollover());
    }
}

#[test]
fn wsr_t03_independent_projects_and_cancellation() {
    let start = datetime!(2025-01-01 08:00 UTC);
    let mut first = make_progress(start, 9 * 60);
    let mut second = make_progress(start, 10 * 60);
    first.configure_session_reset_with_offset(
        ResetPolicy::ScheduledTime,
        Some(11 * 60),
        start.into(),
        utc,
    );
    for now in [
        datetime!(2025-01-01 09:00 UTC),
        datetime!(2025-01-01 10:00 UTC),
    ] {
        first.check_session_schedule_with_offset(now.into(), utc);
        second.check_session_schedule_with_offset(now.into(), utc);
        assert_eq!(first.current_session.counts, COUNTS);
    }
    assert_eq!(second.current_session.counts, Counts::default());
    first.configure_session_reset_with_offset(
        ResetPolicy::Never,
        Some(11 * 60),
        datetime!(2025-01-01 10:30 UTC).into(),
        utc,
    );
    assert!(first.next_session_reset().is_none());
    assert!(!first.check_session_schedule_with_offset(datetime!(2025-01-01 11:00 UTC).into(), utc));
    assert_eq!(first.current_session.counts, COUNTS);
    assert_eq!(
        second.next_session_reset(),
        Some(datetime!(2025-01-02 10:00 UTC).into())
    );

    // Closing drops the active project and timer. The saved state catches up on reopen.
    let mut reopened = round_trip(make_progress(start, 11 * 60));
    assert_eq!(reopened.current_session.counts, COUNTS);
    reopened.open_session_with_offset(datetime!(2025-01-01 12:00 UTC).into(), utc);
    assert_eq!(reopened.current_session.counts, Counts::default());
}

#[test]
fn wsr_t04_next_day_checks_only_on_open() {
    let start = datetime!(2025-01-01 23:00 UTC);
    let tomorrow = datetime!(2025-01-02 01:00 UTC);
    let mut progress = make_progress(start, 9 * 60);
    progress.configure_session_reset_with_offset(
        ResetPolicy::NextDay,
        Some(9 * 60),
        start.into(),
        utc,
    );
    write_word(&mut progress, start);
    assert!(!progress.check_session_schedule_with_offset(tomorrow.into(), utc));
    write_word(&mut progress, tomorrow);
    assert_eq!(progress.current_session.counts.words, 5);
    let history = progress.daily_history.clone();

    let mut progress = round_trip(progress);
    progress.open_session_with_offset(tomorrow.into(), utc);
    assert_eq!(progress.current_session.counts, Counts::default());
    assert_eq!(progress.daily_history, history);
    write_word(&mut progress, tomorrow);
    let mut progress = round_trip(progress);
    progress.open_session_with_offset(tomorrow.into(), utc);
    assert_eq!(progress.current_session.counts.words, 1);
}

#[test]
fn wsr_t05_calendar_and_invalid_schedule_edges() {
    let east = |now| {
        if (datetime!(2025-03-09 07:00 UTC)..datetime!(2025-11-02 06:00 UTC)).contains(&now) {
            offset!(-4)
        } else {
            offset!(-5)
        }
    };
    for (start, minute, due) in [
        (
            datetime!(2025-03-09 05:00 UTC),
            150,
            datetime!(2025-03-09 07:00 UTC),
        ),
        (
            datetime!(2025-11-02 04:00 UTC),
            90,
            datetime!(2025-11-02 05:30 UTC),
        ),
    ] {
        let mut progress = WritingProgress::started_at(start.into());
        progress.current_session.counts = COUNTS;
        progress.configure_session_reset_with_offset(
            ResetPolicy::ScheduledTime,
            Some(minute),
            start.into(),
            east,
        );
        assert_eq!(progress.next_session_reset(), Some(due.into()));
        assert!(
            !progress.check_session_schedule_with_offset((due - Duration::seconds(1)).into(), east)
        );
        assert!(progress.check_session_schedule_with_offset(due.into(), east));
        assert_eq!(progress.current_session.counts, Counts::default());
        progress.current_session.counts = COUNTS;
        let shifted = |_| offset!(-6);
        progress.check_session_schedule_with_offset((due + Duration::hours(1)).into(), shifted);
        assert_eq!(progress.current_session.counts, COUNTS);
        progress.check_session_schedule_with_offset((due - Duration::hours(1)).into(), east);
        assert!(
            !progress.check_session_schedule_with_offset((due + Duration::hours(2)).into(), east)
        );
        assert_eq!(progress.current_session.counts, COUNTS);
    }

    let start = datetime!(2025-01-01 08:00 UTC);
    let due = datetime!(2025-01-01 09:00 UTC);
    let mut saved = serde_json::to_value(make_progress(start, 9 * 60)).unwrap();
    saved.as_object_mut().unwrap().remove("schedule");
    let mut missing: WritingProgress = serde_json::from_value(saved.clone()).unwrap();
    assert!(missing.check_session_schedule_with_offset(due.into(), utc));
    assert_eq!(missing.current_session.counts, Counts::default());
    saved["imported_session"]["reset_minute"] = serde_json::json!("unusable");
    let mut invalid: WritingProgress = serde_json::from_value(saved).unwrap();
    invalid.open_session_with_offset(due.into(), utc);
    assert_eq!(invalid.current_session.counts, COUNTS);
    assert!(invalid.next_session_reset().is_none());
    invalid.configure_session_reset_with_offset(
        ResetPolicy::ScheduledTime,
        Some(10 * 60),
        due.into(),
        utc,
    );
    assert!(invalid.check_session_schedule_with_offset((due + Duration::hours(1)).into(), utc));
    assert_eq!(invalid.current_session.counts, Counts::default());
}
