use super::{ImportedSession, ResetPolicy, Session, WritingProgress, imported::local_offset};
use serde::{Deserialize, Serialize};
use std::time::SystemTime;
use time::{
    Date, Duration, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset, macros::format_description,
};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct Schedule {
    next: Option<SavedBoundary>,
    handled_day: Option<i32>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct SavedBoundary {
    seconds: i64,
    minute: u16,
    offset: i32,
    local_day: i32,
}

impl Schedule {
    pub(super) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

pub(super) struct Boundary {
    pub instant: OffsetDateTime,
    day: Date,
}

impl WritingProgress {
    pub fn configure_session_reset(
        &mut self,
        policy: ResetPolicy,
        minute: Option<u16>,
        now: SystemTime,
    ) {
        self.configure_session_reset_with_offset(policy, minute, now, local_offset);
    }

    fn configure_session_reset_with_offset(
        &mut self,
        policy: ResetPolicy,
        minute: Option<u16>,
        now: SystemTime,
        offset: impl Fn(OffsetDateTime) -> UtcOffset,
    ) {
        let settings = self.imported_session.get_or_insert(ImportedSession {
            reset_policy: None,
            reset_minute: None,
            next_reset: None,
            prior: None,
            pending_first_open: false,
        });
        if settings.reset_policy == Some(policy) && settings.reset_minute == minute {
            return;
        }
        settings.reset_policy = Some(policy);
        settings.reset_minute = minute;
        settings.next_reset = None;
        self.initialize_session_schedule(now, &offset);
    }

    pub(super) fn initialize_session_schedule(
        &mut self,
        now: SystemTime,
        offset: &impl Fn(OffsetDateTime) -> UtcOffset,
    ) {
        self.schedule = Schedule::default();
        if let Some(minute) = self.scheduled_minute() {
            self.save_next_boundary(next_boundary(now.into(), minute, offset), minute, offset);
        }
    }

    pub fn next_session_reset(&self) -> Option<SystemTime> {
        self.scheduled_minute()?;
        let seconds = self.schedule.next?.seconds;
        OffsetDateTime::from_unix_timestamp(seconds)
            .ok()
            .map(Into::into)
    }

    /// Returns true if persisted session state changed.
    pub fn check_session_schedule(&mut self, now: SystemTime) -> bool {
        self.check_session_schedule_with_offset(now, local_offset)
    }

    /// Consumes the outcome even when the platform suppresses notification delivery.
    pub fn take_scheduled_rollover(&mut self) -> bool {
        std::mem::take(&mut self.scheduled_rollover_pending)
    }

    fn scheduled_minute(&self) -> Option<u16> {
        let settings = self.imported_session.as_ref()?;
        (settings.reset_policy == Some(ResetPolicy::ScheduledTime) && !settings.pending_first_open)
            .then_some(settings.reset_minute?)
            .filter(|minute| *minute < 1440)
    }

    pub(super) fn check_session_schedule_with_offset(
        &mut self,
        now: SystemTime,
        offset: impl Fn(OffsetDateTime) -> UtcOffset,
    ) -> bool {
        let Some(minute) = self.scheduled_minute() else {
            return false;
        };
        let now_instant = OffsetDateTime::from(now);
        let before = self.schedule.clone();
        let start = OffsetDateTime::from(self.current_session.started_at);
        let mut boundary = self
            .schedule
            .next
            .and_then(|saved| {
                let instant = OffsetDateTime::from_unix_timestamp(saved.seconds).ok()?;
                let day = Date::from_julian_day(saved.local_day).ok()?;
                if saved.minute != minute {
                    return None;
                }
                if saved.offset == offset(instant).whole_seconds() {
                    Some(Boundary { instant, day })
                } else {
                    // A time-zone change moves the pending local day's boundary.
                    Some(local_boundary(day, minute, &offset))
                }
            })
            .unwrap_or_else(|| {
                self.imported_session
                    .as_ref()
                    .and_then(|settings| settings.next_reset.as_deref())
                    .and_then(|raw| legacy_boundary(raw, minute, start, &offset))
                    .unwrap_or_else(|| self.next_unhandled_boundary(start, minute, &offset))
            });
        if boundary.instant <= now_instant {
            let last_elapsed_day = next_boundary(now_instant, minute, &offset)
                .day
                .previous_day();
            let handled_day = last_elapsed_day.map_or(boundary.day, |day| day.max(boundary.day));
            self.schedule.handled_day = Some(handled_day.to_julian_day());
            self.current_session = Session::new(now);
            self.scheduled_rollover_pending = true;
            boundary = self.next_unhandled_boundary(now_instant, minute, &offset);
        }
        self.save_next_boundary(boundary, minute, &offset);
        self.schedule != before
    }

    fn save_next_boundary(
        &mut self,
        boundary: Boundary,
        minute: u16,
        offset: &impl Fn(OffsetDateTime) -> UtcOffset,
    ) {
        self.schedule.next = Some(SavedBoundary {
            seconds: boundary.instant.unix_timestamp(),
            offset: offset(boundary.instant).whole_seconds(),
            minute,
            local_day: boundary.day.to_julian_day(),
        });
    }

    fn next_unhandled_boundary(
        &self,
        after: OffsetDateTime,
        minute: u16,
        offset: &impl Fn(OffsetDateTime) -> UtcOffset,
    ) -> Boundary {
        let boundary = next_boundary(after, minute, offset);
        let Some(handled_day) = self
            .schedule
            .handled_day
            .and_then(|day| Date::from_julian_day(day).ok())
        else {
            return boundary;
        };
        match handled_day.next_day() {
            Some(day) if boundary.day < day => local_boundary(day, minute, offset),
            _ => boundary,
        }
    }
}

fn legacy_boundary(
    raw: &str,
    minute: u16,
    start: OffsetDateTime,
    offset: &impl Fn(OffsetDateTime) -> UtcOffset,
) -> Option<Boundary> {
    let instant = OffsetDateTime::parse(raw, format_description!("[year]-[month]-[day] [hour]:[minute]:[second] [offset_hour sign:mandatory][offset_minute]"))
        .or_else(|_| PrimitiveDateTime::parse(raw, format_description!("[year]-[month]-[day] [hour]:[minute]:[second]")).map(PrimitiveDateTime::assume_utc))
        .ok()?;
    let local = instant.to_offset(offset(instant));
    let boundary = local_boundary(local.date(), minute, offset);
    (boundary.instant == instant && instant > start).then_some(boundary)
}

pub(super) fn next_boundary(
    after: OffsetDateTime,
    minute: u16,
    offset: &impl Fn(OffsetDateTime) -> UtcOffset,
) -> Boundary {
    let day = after.to_offset(offset(after)).date();
    let boundary = local_boundary(day, minute, offset);
    if boundary.instant > after {
        boundary
    } else {
        local_boundary(day.next_day().unwrap_or(day), minute, offset)
    }
}

fn local_boundary(
    day: Date,
    minute: u16,
    offset: &impl Fn(OffsetDateTime) -> UtcOffset,
) -> Boundary {
    let wall = day.with_time(
        Time::from_hms((minute / 60) as u8, (minute % 60) as u8, 0).expect("validated time"),
    );
    let nominal = wall.assume_utc();
    let before = offset(nominal.saturating_sub(Duration::days(1)));
    let after = offset(nominal.saturating_add(Duration::days(1)));
    let first = wall.assume_offset(before.max(after));
    let second = wall.assume_offset(before.min(after));
    let matches = |instant: OffsetDateTime| {
        instant.to_offset(offset(instant)).date() == day
            && instant.to_offset(offset(instant)).time() == wall.time()
    };
    let instant = if matches(first) {
        first
    } else if matches(second) {
        second
    } else {
        // The two candidate instants straddle a forward jump. Find its first valid second.
        let mut low = first.unix_timestamp();
        let mut high = second.unix_timestamp();
        while high - low > 1 {
            let middle = (low + high) / 2;
            let instant =
                OffsetDateTime::from_unix_timestamp(middle).expect("between valid instants");
            if offset(instant) == before {
                low = middle;
            } else {
                high = middle;
            }
        }
        OffsetDateTime::from_unix_timestamp(high).expect("between valid instants")
    };
    Boundary { instant, day }
}

#[cfg(test)]
mod tests;
