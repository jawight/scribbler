use time::{
    Date, OffsetDateTime, PrimitiveDateTime, format_description::well_known::Rfc3339,
    macros::format_description,
};

pub(crate) enum StoredDate {
    Offset(OffsetDateTime),
    Civil(PrimitiveDateTime),
}

pub(crate) fn parse(stored: &str) -> Option<StoredDate> {
    if let Ok(date) = OffsetDateTime::parse(stored, &Rfc3339) {
        return Some(StoredDate::Offset(date));
    }
    if let Ok(date) = OffsetDateTime::parse(
        stored,
        format_description!(
            "[year]-[month]-[day] [hour]:[minute]:[second][optional [.[subsecond]]] [offset_hour sign:mandatory][offset_minute]"
        ),
    ) {
        return Some(StoredDate::Offset(date));
    }
    if let Some((date, clock)) = stored.split_once([' ', 'T']) {
        let date = Date::parse(date, format_description!("[year]-[month]-[day]")).ok()?;
        let time = time::Time::parse(
            clock,
            format_description!("[hour]:[minute]:[second][optional [.[subsecond]]]"),
        )
        .ok()?;
        return Some(StoredDate::Civil(date.with_time(time)));
    }
    super::valid_date(stored)
        .then(|| Date::parse(stored, format_description!("[year]-[month]-[day]")).ok())
        .flatten()
        .map(|date| StoredDate::Civil(date.midnight()))
}

pub(super) fn display(
    stored: &str,
    timezone: super::CustomDateTimezone,
    settings: &super::CustomDateSettings,
) -> Option<String> {
    let (instant, local) = match parse(stored)? {
        StoredDate::Civil(value) => (value.assume_utc(), false),
        StoredDate::Offset(value) => (value, timezone == super::CustomDateTimezone::Local),
    };
    Some(format(instant, local, settings))
}

#[cfg(target_os = "macos")]
fn format(instant: OffsetDateTime, local: bool, settings: &super::CustomDateSettings) -> String {
    use objc2_foundation::{
        NSDate, NSDateFormatter, NSDateFormatterStyle as Style, NSString, NSTimeZone,
    };

    use super::CustomDatePreset as Preset;

    objc2::rc::autoreleasepool(|_| {
        let date = NSDate::dateWithTimeIntervalSince1970(
            instant.unix_timestamp() as f64 + f64::from(instant.nanosecond()) / 1_000_000_000.0,
        );
        let formatter = NSDateFormatter::new();
        if !local {
            formatter.setTimeZone(Some(&NSTimeZone::timeZoneForSecondsFromGMT(0)));
        }
        if settings.preset == Preset::Custom && !settings.format.is_empty() {
            formatter.setDateFormat(Some(&NSString::from_str(&settings.format)));
        } else {
            let (date_style, time_style) = match settings.preset {
                Preset::Short | Preset::Custom => (Style::ShortStyle, Style::NoStyle),
                Preset::Medium => (Style::MediumStyle, Style::NoStyle),
                Preset::Long => (Style::LongStyle, Style::NoStyle),
                Preset::Full => (Style::FullStyle, Style::NoStyle),
                Preset::ShortWithTime => (Style::ShortStyle, Style::ShortStyle),
                Preset::MediumWithTime => (Style::MediumStyle, Style::ShortStyle),
                Preset::LongWithTime => (Style::LongStyle, Style::ShortStyle),
                Preset::FullWithTime => (Style::FullStyle, Style::ShortStyle),
                Preset::TimeOnly => (Style::NoStyle, Style::ShortStyle),
            };
            formatter.setDateStyle(date_style);
            formatter.setTimeStyle(time_style);
        }
        formatter.stringFromDate(&date).to_string()
    })
}

#[cfg(not(target_os = "macos"))]
fn format(instant: OffsetDateTime, _local: bool, settings: &super::CustomDateSettings) -> String {
    use super::CustomDatePreset as Preset;

    let instant = instant.to_offset(time::UtcOffset::UTC);
    let date = instant.date();
    let clock = format!("{:02}:{:02}", instant.hour(), instant.minute());
    let text = match settings.preset {
        Preset::Medium | Preset::MediumWithTime | Preset::Long | Preset::LongWithTime => {
            format!("{} {}, {}", date.month(), date.day(), date.year())
        }
        Preset::Full | Preset::FullWithTime => format!(
            "{}, {} {}, {}",
            date.weekday(),
            date.month(),
            date.day(),
            date.year()
        ),
        Preset::TimeOnly => return clock,
        _ => date.to_string(),
    };
    match settings.preset {
        Preset::ShortWithTime
        | Preset::MediumWithTime
        | Preset::LongWithTime
        | Preset::FullWithTime => {
            format!("{text} {clock}")
        }
        _ => text,
    }
}
