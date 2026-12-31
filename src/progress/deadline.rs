use std::time::SystemTime;

use time::{
    Date, Duration, OffsetDateTime, PrimitiveDateTime, UtcOffset, macros::format_description,
};

use super::{Counts, Goal, TargetOptions, Unit, WritingProgress, imported::local_offset};

impl TargetOptions {
    pub fn deadline_date(&self) -> Option<Date> {
        let stored = self.deadline.as_deref()?;
        // Imported deadlines include a local time and may include an offset.
        parse_date(stored).or_else(|| {
            OffsetDateTime::parse(
                stored,
                format_description!("[year]-[month]-[day] [hour]:[minute]:[second] [offset_hour sign:mandatory][offset_minute]"),
            )
            .map(|timestamp| timestamp.date())
            .or_else(|_| {
                PrimitiveDateTime::parse(
                    stored,
                    format_description!("[year]-[month]-[day] [hour]:[minute]:[second]"),
                )
                .map(|timestamp| timestamp.date())
            })
            .ok()
        })
    }

    pub fn set_deadline_date(&mut self, input: &str) -> bool {
        let Some(date) = parse_date(input.trim()) else {
            return false;
        };
        self.deadline = Some(date.to_string());
        true
    }

    pub fn days_left(&self, now: SystemTime) -> Option<u64> {
        self.days_left_with_offset(now.into(), &local_offset)
    }

    fn days_left_with_offset(
        &self,
        now: OffsetDateTime,
        offset: &impl Fn(OffsetDateTime) -> UtcOffset,
    ) -> Option<u64> {
        let deadline = self
            .deadline_enabled
            .then(|| self.deadline_date())
            .flatten()?;
        let today = now.to_offset(offset(now)).date();
        let elapsed = local_midnight(deadline, offset) - local_midnight(today, offset);
        let window =
            elapsed.whole_days().max(0) as u64 + u64::from(self.can_write_on_deadline_date);
        let selected = |day| {
            self.writing_days
                .as_ref()
                .is_some_and(|days| days.contains(&day))
        };
        let days_per_week = (1..=7).filter(|day| selected(*day)).count() as u64;
        if window == 0 || days_per_week == 0 || days_per_week == 7 {
            return Some(window);
        }
        let weekday = today.weekday().number_days_from_sunday();
        let partial_week = (0..window % 7)
            .filter(|day| selected((u64::from(weekday) + day).rem_euclid(7) as u8 + 1))
            .count() as u64;
        Some(window / 7 * days_per_week + partial_week + u64::from(!selected(weekday + 1)))
    }
}

impl WritingProgress {
    pub fn can_calculate_session_goal(&self) -> bool {
        self.target_options.deadline_enabled
            && self.target_options.deadline_date().is_some()
            && self
                .writing_goal
                .is_some_and(|goal| goal.unit != Unit::Pages)
    }

    pub fn effective_session_goal(&self) -> Option<Goal> {
        if self.target_options.determined_from_deadline && self.can_calculate_session_goal() {
            self.calculated_session_goal.or(self.session_goal)
        } else {
            self.session_goal
        }
    }

    pub fn recalculate_session_goal(&mut self, draft: Counts, now: SystemTime) -> bool {
        self.recalculate_session_goal_with_offset(draft, now.into(), &local_offset)
    }

    fn recalculate_session_goal_with_offset(
        &mut self,
        draft: Counts,
        now: OffsetDateTime,
        offset: &impl Fn(OffsetDateTime) -> UtcOffset,
    ) -> bool {
        let clear_preference = self
            .writing_goal
            .is_some_and(|goal| goal.unit == Unit::Pages)
            && std::mem::take(&mut self.target_options.determined_from_deadline);
        self.calculated_session_goal = self
            .writing_goal
            .filter(|_| self.target_options.determined_from_deadline)
            .and_then(|goal| {
                let days = self.target_options.days_left_with_offset(now, offset)?;
                let current = self.current_session.counts.value(goal.unit)?;
                let draft = draft.value(goal.unit)?;
                let remaining =
                    (i128::from(goal.amount) + i128::from(current) - i128::from(draft)).max(0);
                let amount = remaining / i128::from(days.max(1));
                Some(Goal {
                    amount: u64::try_from(amount).unwrap_or(u64::MAX),
                    unit: goal.unit,
                })
            });
        clear_preference
    }
}

fn parse_date(input: &str) -> Option<Date> {
    Date::parse(input, format_description!("[year]-[month]-[day]")).ok()
}

fn local_midnight(date: Date, offset: &impl Fn(OffsetDateTime) -> UtcOffset) -> OffsetDateTime {
    let midnight = date.midnight();
    let utc = midnight.assume_utc();
    // Check both sides of a transition. For repeated midnight use its first occurrence.
    [
        utc.saturating_sub(Duration::days(1)),
        utc,
        utc.saturating_add(Duration::days(1)),
    ]
    .into_iter()
    .map(|instant| midnight.assume_offset(offset(instant)))
    .filter(|instant| offset(*instant) == instant.offset())
    .min()
    .unwrap_or_else(|| midnight.assume_offset(offset(utc.saturating_sub(Duration::days(1)))))
}

#[cfg(test)]
mod tests;
