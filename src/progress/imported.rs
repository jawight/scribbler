use super::{Counts, DailyCounts, HistoryTarget, Session, WritingProgress};
use serde::{Deserialize, Serialize};
use std::time::SystemTime;
use time::{Date, OffsetDateTime, UtcOffset};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct TargetOptions {
    pub notify: bool,
    pub current_compile_group_only: bool,
    pub deadline: Option<String>,
    pub deadline_enabled: bool,
    pub show_overrun: bool,
    pub overrun: u64,
    pub determined_from_deadline: bool,
    pub can_write_on_deadline_date: bool,
    pub writing_days: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ResetPolicy {
    ProjectClose,
    NextDay,
    ScheduledTime,
    Never,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ImportedSession {
    pub reset_policy: Option<ResetPolicy>,
    #[serde(default, deserialize_with = "deserialize_reset_minute")]
    pub reset_minute: Option<u16>,
    pub next_reset: Option<String>,
    pub prior: Option<PriorSession>,
    #[serde(default)]
    pub pending_first_open: bool,
}

fn deserialize_reset_minute<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u16>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value
        .as_u64()
        .filter(|minute| *minute < 1440)
        .map(|minute| minute as u16))
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PriorSession {
    pub started_at: Option<i64>,
    pub words: Option<i64>,
    pub characters: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct SparseDailyCounts {
    pub draft_words: Option<i64>,
    pub draft_characters: Option<i64>,
    pub elsewhere_words: Option<i64>,
    pub elsewhere_characters: Option<i64>,
    pub cumulative_words: Option<i64>,
    pub cumulative_characters: Option<i64>,
    pub session_target: Option<HistoryTarget>,
}

impl SparseDailyCounts {
    pub(super) fn net(&self) -> [i64; 4] {
        [
            self.draft_words.unwrap_or(0),
            self.draft_characters.unwrap_or(0),
            self.elsewhere_words.unwrap_or(0),
            self.elsewhere_characters.unwrap_or(0),
        ]
    }

    pub(super) fn replace_net(
        &mut self,
        [words, characters, other_words, other_characters]: [i64; 4],
    ) {
        self.draft_words = Some(words);
        self.draft_characters = Some(characters);
        self.elsewhere_words = Some(other_words);
        self.elsewhere_characters = Some(other_characters);
    }

    pub(super) fn record(&mut self, in_draft: bool, difference: Counts) {
        let (words, characters) = if in_draft {
            (&mut self.draft_words, &mut self.draft_characters)
        } else {
            (&mut self.elsewhere_words, &mut self.elsewhere_characters)
        };
        if difference.words != 0 {
            *words = Some(words.unwrap_or(0).saturating_add(difference.words));
        }
        if difference.characters != 0 {
            *characters = Some(
                characters
                    .unwrap_or(0)
                    .saturating_add(difference.characters),
            );
        }
    }

    pub(super) fn displayed(&self) -> DailyCounts {
        let [words, characters, other_words, other_characters] = self.net();
        DailyCounts {
            draft: Counts { words, characters },
            elsewhere: Counts {
                words: other_words,
                characters: other_characters,
            },
            cumulative_draft: match (self.cumulative_words, self.cumulative_characters) {
                (None, None) => None,
                (words, characters) => Some(Counts {
                    words: words.unwrap_or(0),
                    characters: characters.unwrap_or(0),
                }),
            },
            session_target: self.session_target,
        }
    }
}

impl WritingProgress {
    pub(crate) fn reconcile_recent(&mut self, date: Date, net: [i64; 4]) {
        let key = date.to_string();
        if let Some(record) = self
            .imported_daily_history
            .get_mut(&key)
            .and_then(|rows| rows.last_mut())
        {
            if record.net() != net {
                record.replace_net(net);
            }
        } else if net != [0; 4] {
            let mut record = SparseDailyCounts::default();
            record.replace_net(net);
            self.imported_daily_history.insert(key, vec![record]);
        }
    }

    /// Apply the reset policy when the project enters a workspace.
    pub fn open_session(&mut self, now: SystemTime) {
        self.open_session_with_offset(now, local_offset);
    }

    /// The offset provider is queried for each instant, including the prior session date.
    pub fn open_session_with_offset(
        &mut self,
        now: SystemTime,
        offset: impl Fn(OffsetDateTime) -> UtcOffset,
    ) {
        let allow_negatives = self.allows_negatives();
        let Some(settings) = &mut self.imported_session else {
            return;
        };
        let policy = settings.reset_policy;
        let now_instant = OffsetDateTime::from(now);
        let reset_minute = settings.reset_minute.filter(|minute| *minute < 1440);
        let same_day = |start: OffsetDateTime| {
            start.to_offset(offset(start)).date()
                == now_instant.to_offset(offset(now_instant)).date()
        };
        if std::mem::take(&mut settings.pending_first_open) {
            self.current_session = Session::new(now);
            if let Some(prior) = &settings.prior {
                let resume = match policy {
                    Some(ResetPolicy::Never) => true,
                    Some(ResetPolicy::ScheduledTime) if reset_minute.is_none() => true,
                    Some(ResetPolicy::NextDay | ResetPolicy::ScheduledTime) => prior
                        .started_at
                        .and_then(|seconds| OffsetDateTime::from_unix_timestamp(seconds).ok())
                        .is_some_and(|start| match reset_minute {
                            Some(minute) if policy == Some(ResetPolicy::ScheduledTime) => {
                                super::schedule::next_boundary(start, minute, &offset).instant
                                    > now_instant
                            }
                            _ => same_day(start),
                        }),
                    _ => false,
                };
                if resume {
                    let counts = Counts {
                        words: prior.words.unwrap_or(0),
                        characters: prior.characters.unwrap_or(0),
                    };
                    self.current_session.counts = if allow_negatives {
                        counts
                    } else {
                        counts.nonnegative()
                    };
                }
            }
            // First open uses the imported resume rule, then establishes a fresh schedule.
            self.initialize_session_schedule(now, &offset);
            return;
        } else if policy == Some(ResetPolicy::ProjectClose)
            || (policy == Some(ResetPolicy::NextDay)
                && !same_day(self.current_session.started_at.into()))
        {
            self.current_session = Session::new(now);
        }
        self.check_session_schedule_with_offset(now, offset);
    }
}

#[cfg(target_os = "macos")]
pub(super) fn local_offset(instant: OffsetDateTime) -> UtcOffset {
    use objc2_foundation::{NSDate, NSTimeZone};

    let date = NSDate::dateWithTimeIntervalSince1970(instant.unix_timestamp() as f64);
    let seconds = NSTimeZone::localTimeZone().secondsFromGMTForDate(&date);
    UtcOffset::from_whole_seconds(seconds as i32).unwrap_or(UtcOffset::UTC)
}

#[cfg(not(target_os = "macos"))]
pub(super) fn local_offset(_instant: OffsetDateTime) -> UtcOffset {
    UtcOffset::UTC
}
