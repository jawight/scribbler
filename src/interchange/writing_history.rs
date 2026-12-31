use std::{path::Path, str::FromStr};

use roxmltree::{Document, Node};
use time::{Date, OffsetDateTime, PrimitiveDateTime, Time, macros::format_description};

use crate::progress::{
    Goal, HistoryTarget, HistoryTargetUnit, ImportedSession, PriorSession, ResetPolicy, Scope,
    SparseDailyCounts, Unit, WritingProgress,
};

use super::{child, read_member};

pub(super) fn read(root: &Path, manifest: Node<'_, '_>) -> (Option<WritingProgress>, Vec<String>) {
    let mut warnings = Vec::new();
    let mut progress = WritingProgress::new();
    let targets = child(manifest, "ProjectTargets");
    let recent = child(manifest, "RecentWritingHistory");
    let history = read_member(root, &root.join("Files/writing.history"));
    let present = targets.is_some() || recent.is_some() || matches!(&history, Ok(Some(_)));
    if let Some(targets) = targets {
        read_targets(targets, &mut progress, &mut warnings);
    }
    match history {
        Ok(Some(bytes)) => {
            let document = std::str::from_utf8(&bytes)
                .ok()
                .and_then(|xml| Document::parse(xml).ok());
            match document {
                Some(document) if document.root_element().has_tag_name("WritingHistory") => {
                    read_days(document.root_element(), &mut progress, &mut warnings);
                }
                _ => warnings.push("Could not read the optional writing history.".into()),
            }
        }
        Ok(None) => {}
        Err(error) => warnings.push(format!(
            "Could not read the optional writing history. {error}"
        )),
    }
    if let Some(recent) = recent {
        if let Some((date, counts)) = read_recent(recent) {
            progress.reconcile_recent(date, counts);
        } else {
            warnings.push("Skipped the malformed recent writing snapshot.".into());
        }
    }
    (present.then_some(progress), warnings)
}

fn read_targets(node: Node<'_, '_>, progress: &mut WritingProgress, warnings: &mut Vec<String>) {
    progress.target_options.notify = flag(node, "Notify");
    let draft = child(node, "DraftTarget");
    if let Some(draft) = draft {
        progress.writing_goal = read_goal(draft, "Draft", warnings);
        if flag(draft, "CountIncludedOnly") {
            progress.scope = Scope::IncludedWriting;
        }
        let options = &mut progress.target_options;
        options.current_compile_group_only = flag(draft, "CurrentCompileGroupOnly");
        options.deadline =
            stored_timestamp(draft.attribute("Deadline"), "Draft deadline", warnings);
        options.deadline_enabled = (options.deadline.is_some()
            || draft.attribute("IgnoreDeadline").is_some())
            && !flag(draft, "IgnoreDeadline");
        options.show_overrun = flag(draft, "ShowOverrun");
        options.overrun = parse(
            draft.attribute("Buffer"),
            "Draft overrun allowance",
            warnings,
        )
        .unwrap_or_default();
    }

    let target = child(node, "SessionTarget");
    let mut reset_policy = None;
    let mut reset_minute = None;
    let mut next_reset = None;
    if let Some(target) = target {
        progress.session_goal = read_goal(target, "session", warnings);
        progress.count_anywhere = !flag(target, "CountDraftOnly");
        progress.set_allow_negatives(flag(target, "AllowNegatives"));
        let options = &mut progress.target_options;
        options.determined_from_deadline = flag(target, "DeterminedFromDeadline");
        options.can_write_on_deadline_date = flag(target, "CanWriteOnDeadlineDate");
        if let Some(raw) = target.attribute("WritingDays") {
            options.writing_days = writing_days(raw);
            if options.writing_days.is_none() {
                warnings.push("Skipped a malformed writing-day selection.".into());
            }
        }
        reset_policy = target.attribute("ResetType").map(|value| {
            if value.eq_ignore_ascii_case("ProjectClose") {
                ResetPolicy::ProjectClose
            } else if value.eq_ignore_ascii_case("NextDay") {
                ResetPolicy::NextDay
            } else if value.eq_ignore_ascii_case("Never") {
                ResetPolicy::Never
            } else {
                ResetPolicy::ScheduledTime
            }
        });
        if let Some(raw) = target.attribute("ResetTime") {
            reset_minute = Time::parse(raw, format_description!("[hour]:[minute]"))
                .ok()
                .map(|clock| u16::from(clock.hour()) * 60 + u16::from(clock.minute()));
            if reset_minute.is_none() {
                warnings.push("Skipped a malformed session reset time.".into());
            }
        } else if target
            .attribute("ResetType")
            .is_some_and(|value| value.eq_ignore_ascii_case("Midnight"))
        {
            reset_minute = Some(0);
        }
        if reset_policy.is_none() && reset_minute.is_some() {
            reset_policy = Some(ResetPolicy::ScheduledTime);
        }
        next_reset = stored_timestamp(
            target.attribute("NextResetDate"),
            "next session reset",
            warnings,
        );
    }
    let prior = child(node, "PreviousSession").map(|prior| {
        let started_at = stored_timestamp(prior.attribute("Date"), "prior session date", warnings)
            .and_then(|raw| timestamp(&raw))
            .map(OffsetDateTime::unix_timestamp);
        PriorSession {
            started_at,
            words: parse(prior.attribute("Words"), "prior session words", warnings),
            characters: parse(
                prior.attribute("Characters"),
                "prior session characters",
                warnings,
            ),
        }
    });
    if target.is_some() || prior.is_some() {
        progress.imported_session = Some(ImportedSession {
            reset_policy,
            reset_minute,
            next_reset,
            prior,
            pending_first_open: true,
        });
    }
}

fn read_goal(node: Node<'_, '_>, name: &str, warnings: &mut Vec<String>) -> Option<Goal> {
    let amount = parse(node.text(), &format!("{name} goal quantity"), warnings)?;
    let unit = match node.attribute("Type") {
        Some("Characters") => Unit::Characters,
        Some("Pages") => Unit::Pages,
        _ => Unit::Words,
    };
    Some(Goal { amount, unit })
}

fn read_days(root: Node<'_, '_>, progress: &mut WritingProgress, warnings: &mut Vec<String>) {
    let days = root.children().filter(|node| node.has_tag_name("Day"));
    for (index, node) in days.enumerate() {
        let number = index + 1;
        let Some(date) = node.text().and_then(|raw| {
            let raw = raw.trim();
            let bytes = raw.as_bytes();
            if bytes.len() != 10
                || !bytes.iter().enumerate().all(|(index, byte)| match index {
                    4 | 7 => *byte == b'-',
                    _ => byte.is_ascii_digit(),
                })
            {
                return None;
            }
            Date::parse(raw, format_description!("[year]-[month]-[day]")).ok()
        }) else {
            warnings.push(format!(
                "Skipped writing history row {number} with an invalid date."
            ));
            continue;
        };
        let mut count = |key| {
            parse(
                node.attribute(key),
                &format!("writing history row {number} ({key})"),
                warnings,
            )
        };
        let row = SparseDailyCounts {
            draft_words: count("dwc"),
            draft_characters: count("dcc"),
            elsewhere_words: count("owc"),
            elsewhere_characters: count("occ"),
            cumulative_words: count("dtwc"),
            cumulative_characters: count("dtcc"),
            session_target: count("s").map(|amount| {
                let unit = match node.attribute("st") {
                    Some(value) if value.eq_ignore_ascii_case("c") => HistoryTargetUnit::Characters,
                    Some(value) if value.eq_ignore_ascii_case("p") => HistoryTargetUnit::Pages,
                    _ => HistoryTargetUnit::Words,
                };
                HistoryTarget { amount, unit }
            }),
        };
        progress
            .imported_daily_history
            .entry(date.to_string())
            .or_default()
            .push(row);
    }
}

fn read_recent(node: Node<'_, '_>) -> Option<(Date, [i64; 4])> {
    let date = timestamp(node.attribute("Date")?)?.date();
    let count = |key| match child(node, key) {
        Some(node) => node.text()?.trim().parse().ok(),
        None => Some(0),
    };
    Some((
        date,
        [
            count("DraftWordCount")?,
            count("DraftCharCount")?,
            count("OtherWordCount")?,
            count("OtherCharCount")?,
        ],
    ))
}

fn flag(node: Node<'_, '_>, key: &str) -> bool {
    node.attribute(key)
        .is_some_and(|value| value.eq_ignore_ascii_case("yes"))
}

fn parse<T: FromStr>(value: Option<&str>, field: &str, warnings: &mut Vec<String>) -> Option<T> {
    let value = value?;
    match value.trim().parse() {
        Ok(value) => Some(value),
        Err(_) => {
            warnings.push(format!("Skipped a malformed value for {field}."));
            None
        }
    }
}

fn stored_timestamp(
    value: Option<&str>,
    field: &str,
    warnings: &mut Vec<String>,
) -> Option<String> {
    let value = value?;
    if timestamp(value).is_some() {
        Some(value.to_owned())
    } else {
        warnings.push(format!("Skipped a malformed timestamp for {field}."));
        None
    }
}

fn timestamp(raw: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(
        raw,
        format_description!("[year]-[month]-[day] [hour]:[minute]:[second] [offset_hour sign:mandatory][offset_minute]"),
    )
    .or_else(|_| {
        PrimitiveDateTime::parse(
            raw,
            format_description!("[year]-[month]-[day] [hour]:[minute]:[second]"),
        )
        .map(PrimitiveDateTime::assume_utc)
    })
    .ok()
}

fn writing_days(raw: &str) -> Option<Vec<u8>> {
    let mut days = Vec::new();
    if raw.is_empty() {
        return Some(days);
    }
    for part in raw.split(", ") {
        let (start, end) = part.split_once('-').unwrap_or((part, part));
        let start = start.parse::<u8>().ok()?;
        let end = end.parse::<u8>().ok()?;
        if !(1..=7).contains(&start) || !(start..=7).contains(&end) {
            return None;
        }
        days.extend(start..=end);
    }
    days.sort_unstable();
    days.dedup();
    Some(days)
}
