use time::OffsetDateTime;

use crate::project::Item;

#[derive(Clone, Copy)]
enum Timestamp {
    Created,
    Modified,
}

#[derive(Clone, Copy)]
pub(super) enum Direction {
    Exact,
    Forward,
    Before,
}

impl Direction {
    fn matches<T: Ord>(self, value: T, boundary: T) -> bool {
        match self {
            Self::Exact => value == boundary,
            Self::Forward => value >= boundary,
            Self::Before => value < boundary,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CivilDate {
    year: i32,
    month: u8,
    day: u8,
}

#[derive(Clone, Copy)]
pub(super) enum Unit {
    Day,
    Week,
    Month,
    Year,
}

pub(super) enum Argument {
    Year(i32, Direction),
    Day(CivilDate, Direction),
    Relative(Option<i32>, Unit, Direction),
}

pub(super) struct Qualifier {
    timestamp: Timestamp,
    argument: Argument,
}

pub(super) fn split(query: &str) -> Option<(&str, Qualifier)> {
    let lower = query.to_ascii_lowercase();
    let (at, timestamp) = lower
        .find("mdate:")
        .map(|at| (at, Timestamp::Modified))
        .or_else(|| lower.find("cdate:").map(|at| (at, Timestamp::Created)))?;
    let argument = parse_argument(&query[at + "mdate:".len()..])?;
    Some((
        query[..at].trim_end(),
        Qualifier {
            timestamp,
            argument,
        },
    ))
}

pub(super) fn parse_argument(raw: &str) -> Option<Argument> {
    let (direction, argument) = match raw.as_bytes().first() {
        Some(b'>') => (Direction::Forward, &raw[1..]),
        Some(b'<') => (Direction::Before, &raw[1..]),
        _ => (Direction::Exact, raw),
    };
    let after_space = argument
        .strip_prefix(char::is_whitespace)
        .unwrap_or(argument);
    let absolute = if matches!(direction, Direction::Exact) {
        argument
    } else {
        after_space
    };
    Some(match absolute.as_bytes() {
        [a, b, c, d] if [a, b, c, d].into_iter().all(u8::is_ascii_digit) => {
            Argument::Year(absolute.parse().ok()?, direction)
        }
        [_, _, _, _, b'/' | b'-', _, _, b'/' | b'-', _, _]
            if absolute
                .as_bytes()
                .iter()
                .enumerate()
                .all(|(i, byte)| i == 4 || i == 7 || byte.is_ascii_digit()) =>
        {
            Argument::Day(
                CivilDate {
                    year: absolute[..4].parse().ok()?,
                    month: absolute[5..7].parse().ok()?,
                    day: absolute[8..].parse().ok()?,
                },
                direction,
            )
        }
        _ => {
            let unit = match after_space.as_bytes().last()?.to_ascii_lowercase() {
                b'd' => Unit::Day,
                b'w' => Unit::Week,
                b'm' => Unit::Month,
                b'y' => Unit::Year,
                _ => return None,
            };
            let count = &after_space[..after_space.len() - 1];
            if count.is_empty() || !count.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let count = count.trim_start_matches('0');
            Argument::Relative(
                if count.is_empty() {
                    Some(0)
                } else {
                    count.parse().ok()
                },
                unit,
                direction,
            )
        }
    })
}

enum Comparison {
    Year(i32, Direction),
    Day(CivilDate),
    Threshold(i128, Direction),
    Never,
}

pub(super) struct DateMatch {
    timestamp: Timestamp,
    condition: CalendarMatch,
}

pub(super) struct CalendarMatch {
    comparison: Comparison,
    calendar: Calendar,
}

impl Qualifier {
    pub(super) fn prepare(self) -> DateMatch {
        self.prepare_with(Calendar::current(), OffsetDateTime::now_utc())
    }

    fn prepare_with(self, calendar: Calendar, now: OffsetDateTime) -> DateMatch {
        DateMatch {
            timestamp: self.timestamp,
            condition: CalendarMatch::prepare(&self.argument, calendar, now),
        }
    }
}

impl CalendarMatch {
    pub(super) fn for_timezone(
        argument: &Argument,
        timezone: crate::metadata::CustomDateTimezone,
        now: OffsetDateTime,
    ) -> Self {
        use crate::metadata::CustomDateTimezone;
        let calendar = match timezone {
            CustomDateTimezone::Local => Calendar::current(),
            CustomDateTimezone::Utc => Calendar::utc(),
        };
        Self::prepare(argument, calendar, now)
    }

    fn prepare(argument: &Argument, calendar: Calendar, now: OffsetDateTime) -> Self {
        let comparison = match *argument {
            Argument::Year(year, direction) => Comparison::Year(year, direction),
            Argument::Day(day, Direction::Exact) => Comparison::Day(day),
            // Invalid civil thresholds currently match nothing. Full-date comparator
            // whitespace uses the parsed date pending a desktop comparison.
            Argument::Day(day, direction) => {
                calendar.midnight(day).map_or(Comparison::Never, |instant| {
                    Comparison::Threshold(instant, direction)
                })
            }
            // Static evidence predicts that week forms reject all eligible items.
            Argument::Relative(_, Unit::Week, _) => Comparison::Never,
            Argument::Relative(count, unit, direction) => count
                .and_then(|count| calendar.relative_midnight(now, count, unit))
                .map_or(Comparison::Never, |instant| {
                    Comparison::Threshold(instant, direction)
                }),
        };
        Self {
            comparison,
            calendar,
        }
    }

    pub(super) fn matches_custom_date(&self, stored: &str) -> bool {
        use crate::metadata::custom_date::{self, StoredDate};
        let instant = match custom_date::parse(stored) {
            Some(StoredDate::Offset(instant)) => instant,
            Some(StoredDate::Civil(date)) => {
                let Some(instant) = self.calendar.civil_time(date) else {
                    return false;
                };
                instant
            }
            None => return false,
        };
        self.matches_instant(instant)
    }

    fn matches_instant(&self, instant: OffsetDateTime) -> bool {
        match self.comparison {
            Comparison::Year(year, direction) => {
                direction.matches(self.calendar.day(instant).year, year)
            }
            Comparison::Day(day) => self.calendar.day(instant) == day,
            Comparison::Threshold(boundary, Direction::Before) => {
                instant.unix_timestamp_nanos() < boundary
            }
            Comparison::Threshold(boundary, _) => instant.unix_timestamp_nanos() >= boundary,
            Comparison::Never => false,
        }
    }
}

impl DateMatch {
    pub(super) fn matches(&self, item: &Item) -> bool {
        let timestamp = match self.timestamp {
            Timestamp::Created => &item.created_at,
            Timestamp::Modified => &item.modified_at,
        };
        let Some(instant) = timestamp
            .as_ref()
            .and_then(crate::project::ItemTimestamp::unix_timestamp_nanos)
            .and_then(|ns| OffsetDateTime::from_unix_timestamp_nanos(ns).ok())
        else {
            return false;
        };
        self.condition.matches_instant(instant)
    }
}

#[cfg(target_os = "macos")]
struct Calendar(objc2::rc::Retained<objc2_foundation::NSCalendar>);

#[cfg(target_os = "macos")]
impl Calendar {
    fn current() -> Self {
        Self(objc2_foundation::NSCalendar::currentCalendar())
    }

    fn utc() -> Self {
        use objc2_foundation::NSTimeZone;
        let calendar = Self::current();
        calendar
            .0
            .setTimeZone(&NSTimeZone::timeZoneForSecondsFromGMT(0));
        calendar
    }

    fn civil_time(&self, date: time::PrimitiveDateTime) -> Option<OffsetDateTime> {
        use objc2_foundation::NSDateComponents;

        objc2::rc::autoreleasepool(|_| {
            let components = NSDateComponents::new();
            components.setYear(date.year() as isize);
            components.setMonth(u8::from(date.month()).into());
            components.setDay(date.day().into());
            components.setHour(date.hour().into());
            components.setMinute(date.minute().into());
            components.setSecond(date.second().into());
            let seconds = self
                .0
                .dateFromComponents(&components)?
                .timeIntervalSince1970();
            OffsetDateTime::from_unix_timestamp_nanos(
                seconds as i128 * 1_000_000_000 + i128::from(date.nanosecond()),
            )
            .ok()
        })
    }

    fn day(&self, instant: OffsetDateTime) -> CivilDate {
        use objc2_foundation::{NSCalendarUnit, NSDate};

        objc2::rc::autoreleasepool(|_| {
            // Flooring avoids rounding an instant just before midnight into the next day.
            let date = NSDate::dateWithTimeIntervalSince1970(instant.unix_timestamp() as f64);
            let day = self.0.components_fromDate(
                NSCalendarUnit::Year | NSCalendarUnit::Month | NSCalendarUnit::Day,
                &date,
            );
            CivilDate {
                year: day.year() as i32,
                month: day.month() as u8,
                day: day.day() as u8,
            }
        })
    }

    fn midnight(&self, day: CivilDate) -> Option<i128> {
        use objc2_foundation::NSDateComponents;

        objc2::rc::autoreleasepool(|_| {
            let components = NSDateComponents::new();
            components.setYear(day.year as isize);
            components.setMonth(day.month.into());
            components.setDay(day.day.into());
            let date = self.0.dateFromComponents(&components)?;
            let date = self.0.startOfDayForDate(&date);
            let instant =
                OffsetDateTime::from_unix_timestamp(date.timeIntervalSince1970() as i64).ok()?;
            (self.day(instant) == day).then_some(instant.unix_timestamp_nanos())
        })
    }

    fn relative_midnight(&self, now: OffsetDateTime, count: i32, unit: Unit) -> Option<i128> {
        use objc2_foundation::{NSCalendarOptions, NSCalendarUnit, NSDate};

        let unit = match unit {
            Unit::Day => NSCalendarUnit::Day,
            Unit::Month => NSCalendarUnit::Month,
            Unit::Year => NSCalendarUnit::Year,
            Unit::Week => unreachable!("week forms have no matching rule"),
        };
        objc2::rc::autoreleasepool(|_| {
            let now = NSDate::dateWithTimeIntervalSince1970(now.unix_timestamp() as f64);
            let today = self.0.startOfDayForDate(&now);
            let date = self.0.dateByAddingUnit_value_toDate_options(
                unit,
                -(count as isize),
                &today,
                NSCalendarOptions::empty(),
            )?;
            let date = self.0.startOfDayForDate(&date);
            Some(date.timeIntervalSince1970() as i128 * 1_000_000_000)
        })
    }
}

#[cfg(not(target_os = "macos"))]
struct Calendar;

#[cfg(not(target_os = "macos"))]
impl Calendar {
    fn current() -> Self {
        Self
    }

    fn utc() -> Self {
        Self
    }

    fn civil_time(&self, date: time::PrimitiveDateTime) -> Option<OffsetDateTime> {
        Some(date.assume_utc())
    }

    fn day(&self, instant: OffsetDateTime) -> CivilDate {
        CivilDate {
            year: instant.year(),
            month: instant.month() as u8,
            day: instant.day(),
        }
    }

    fn midnight(&self, day: CivilDate) -> Option<i128> {
        let date =
            time::Date::from_calendar_date(day.year, day.month.try_into().ok()?, day.day).ok()?;
        Some(date.midnight().assume_utc().unix_timestamp_nanos())
    }

    fn relative_midnight(&self, now: OffsetDateTime, count: i32, unit: Unit) -> Option<i128> {
        let today = now.date();
        let date = match unit {
            Unit::Day => today.checked_sub(time::Duration::days(count.into()))?,
            Unit::Month | Unit::Year => {
                let months = if matches!(unit, Unit::Year) {
                    count.checked_mul(12)?
                } else {
                    count
                };
                let offset = (today.year() * 12 + i32::from(u8::from(today.month())) - 1)
                    .checked_sub(months)?;
                let year = offset.div_euclid(12);
                let month = time::Month::try_from((offset.rem_euclid(12) + 1) as u8).ok()?;
                let day = today.day().min(month.length(year));
                time::Date::from_calendar_date(year, month, day).ok()?
            }
            Unit::Week => unreachable!("week forms have no matching rule"),
        };
        Some(date.midnight().assume_utc().unix_timestamp_nanos())
    }
}

#[cfg(test)]
mod tests;
