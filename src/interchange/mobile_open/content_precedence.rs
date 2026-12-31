//! Content decisions for one participating item matched by stable identity.
//!
//! The importer owns decoding and validation, chooses Binder placement, and
//! materializes complete field groups or original payloads from these decisions.

use std::{
    cmp::Ordering,
    time::{Duration, SystemTime},
};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Side {
    Desktop,
    Mobile,
}

#[derive(Clone, Copy)]
pub(super) struct RichText<'a> {
    pub bytes: &'a [u8],
    pub text: &'a str,
    // Some("") represents a present companion with no readable text.
    pub linked_note_text: Option<&'a str>,
    pub annotated_body: Option<&'a crate::rich_text::RichText>,
}

pub(super) struct ItemContent<'a> {
    pub body: Option<RichText<'a>>,
    pub notes: Option<RichText<'a>>,
    pub synopsis: Option<&'a str>,
    pub binder_date: SystemTime,
    // Body date for text items, media date for other items.
    pub main_file_date: Option<SystemTime>,
    pub notes_date: Option<SystemTime>,
    pub synopsis_date: Option<SystemTime>,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct FieldSources {
    pub body: Option<Side>,
    pub notes: Option<Side>,
    pub synopsis: Option<Side>,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum ContentDecision {
    Fields(FieldSources),
    // Both original payloads are required. The other side supplies the copy.
    Conflict { shared: Side },
}

/// Call before decoding for comparison. The desktop date is the current
/// Binder date after any newer-record attribute transfer.
pub(super) fn needs_comparison(
    incoming_participates: bool,
    cached_desktop_date: Option<SystemTime>,
    current_desktop_date: SystemTime,
) -> bool {
    incoming_participates && cached_desktop_date.is_none_or(|cached| cached < current_desktop_date)
}

pub(super) fn compare_content(
    desktop: &ItemContent<'_>,
    mobile: &ItemContent<'_>,
    base: Side,
) -> ContentDecision {
    let fields = || {
        Some(FieldSources {
            body: compare_field(desktop.body, mobile.body, |desktop, mobile| {
                compare_rich_text(desktop, mobile, true)
            })?,
            notes: compare_field(desktop.notes, mobile.notes, |desktop, mobile| {
                compare_rich_text(desktop, mobile, false)
            })?,
            synopsis: compare_field(desktop.synopsis, mobile.synopsis, containment)?,
        })
    };
    match fields() {
        Some(fields) => ContentDecision::Fields(fields),
        None => ContentDecision::Conflict {
            shared: newer_payload(desktop, mobile, base),
        },
    }
}

// The outer option indicates resolution. The inner option identifies the source,
// or represents a field absent from both sides.
fn compare_field<T>(
    desktop: Option<T>,
    mobile: Option<T>,
    compare: impl FnOnce(T, T) -> Option<Side>,
) -> Option<Option<Side>> {
    match (desktop, mobile) {
        (Some(desktop), Some(mobile)) => compare(desktop, mobile).map(Some),
        (Some(_), None) => Some(Some(Side::Desktop)),
        (None, Some(_)) => Some(Some(Side::Mobile)),
        (None, None) => Some(None),
    }
}

fn compare_rich_text(
    desktop: RichText<'_>,
    mobile: RichText<'_>,
    prefer_present_companion: bool,
) -> Option<Side> {
    if desktop.annotated_body.is_some() || mobile.annotated_body.is_some() {
        let winner = containment(desktop.text, mobile.text)?;
        let (selected, other) = match winner {
            Side::Desktop => (desktop, mobile),
            Side::Mobile => (mobile, desktop),
        };
        return other
            .annotated_body
            .is_none_or(|other_body| {
                selected.annotated_body.is_some_and(|selected_body| {
                    selected_body.contains_imported_linked_notes(
                        selected.text,
                        other_body,
                        other.text,
                    )
                })
            })
            .then_some(winner);
    }

    if desktop.bytes == mobile.bytes {
        return Some(
            if prefer_present_companion
                && desktop.linked_note_text.is_some()
                && mobile.linked_note_text.is_none()
            {
                Side::Desktop
            } else {
                Side::Mobile
            },
        );
    }

    let winner = containment(desktop.text, mobile.text)?;
    let (selected, other) = match winner {
        Side::Desktop => (desktop, mobile),
        Side::Mobile => (mobile, desktop),
    };
    let other_notes = other.linked_note_text.unwrap_or_default();
    (other_notes.is_empty()
        || selected
            .linked_note_text
            .unwrap_or_default()
            .to_lowercase()
            .contains(&other_notes.to_lowercase()))
    .then_some(winner)
}

fn containment(desktop: &str, mobile: &str) -> Option<Side> {
    let desktop = desktop.to_lowercase();
    let mobile = mobile.to_lowercase();
    if mobile.contains(&desktop) {
        return Some(Side::Mobile);
    }
    if desktop.contains(&mobile) {
        return Some(Side::Desktop);
    }

    let desktop_unmatched = unmatched_paragraphs(&desktop, &mobile);
    let mobile_unmatched = unmatched_paragraphs(&mobile, &desktop);
    if desktop_unmatched.is_empty() {
        return Some(Side::Mobile);
    }
    if mobile_unmatched.is_empty() {
        return Some(Side::Desktop);
    }
    if desktop_unmatched.len() > 5 || mobile_unmatched.len() > 5 {
        return None;
    }

    if all_paragraphs_accounted_for(&desktop_unmatched, &mobile_unmatched) {
        return Some(Side::Mobile);
    }
    all_paragraphs_accounted_for(&mobile_unmatched, &desktop_unmatched).then_some(Side::Desktop)
}

// Six results suffice to tell whether the bounded comparison is available.
fn unmatched_paragraphs<'a>(text: &'a str, other: &str) -> Vec<&'a str> {
    let mut unmatched = Vec::new();
    for paragraph in text.split(['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}']) {
        if !paragraph.trim().is_empty()
            && !unmatched.contains(&paragraph)
            && !other.contains(paragraph)
        {
            unmatched.push(paragraph);
            if unmatched.len() == 6 {
                break;
            }
        }
    }
    unmatched
}

fn all_paragraphs_accounted_for(shorter: &[&str], longer: &[&str]) -> bool {
    shorter
        .iter()
        .all(|shorter| longer.iter().any(|longer| bounded_match(shorter, longer)))
}

fn bounded_match(shorter: &str, longer: &str) -> bool {
    let shorter_len = shorter.encode_utf16().count();
    let longer_len = longer.encode_utf16().count();
    if shorter_len >= longer_len {
        return false;
    }

    let mut remaining_words = longer.split_whitespace();
    let mut matching_words = 0;
    let mut missed_words = 0;
    for word in shorter.split_whitespace() {
        let mut search = remaining_words.clone();
        if search.any(|candidate| candidate == word) {
            matching_words += 1;
            remaining_words = search;
        } else {
            missed_words += 1;
            if missed_words > 2 {
                return false;
            }
        }
    }
    if matching_words <= 4 && longer_len > 99 {
        return false;
    }

    let mut remaining_chars = longer.chars().enumerate();
    let mut previous = None;
    let mut gaps = 0;
    for character in shorter.chars() {
        let Some((index, _)) = remaining_chars.find(|&(_, candidate)| candidate == character)
        else {
            return false;
        };
        if previous.is_some_and(|previous| index > previous + 1) {
            gaps += 1;
        }
        previous = Some(index);
    }
    // gaps / shorter_len < 0.1, with integer arithmetic and no rounding.
    gaps < 2 || gaps <= (shorter_len - 1) / 10
}

fn newer_payload(desktop: &ItemContent<'_>, mobile: &ItemContent<'_>, base: Side) -> Side {
    let candidate_order = match (adjusted_candidate(desktop), adjusted_candidate(mobile)) {
        (Some(desktop), Some(mobile)) => desktop.cmp(&mobile),
        _ => Ordering::Equal,
    };
    match candidate_order.then_with(|| desktop.binder_date.cmp(&mobile.binder_date)) {
        Ordering::Greater => Side::Desktop,
        Ordering::Less => Side::Mobile,
        Ordering::Equal => base,
    }
}

fn adjusted_candidate(item: &ItemContent<'_>) -> Option<SystemTime> {
    let candidate = item
        .main_file_date
        .max(item.notes_date)
        .max(item.synopsis_date)?;
    if candidate
        .duration_since(item.binder_date)
        .is_ok_and(|offset| offset > Duration::from_secs(2))
    {
        return Some(item.binder_date);
    }
    Some(candidate)
}
