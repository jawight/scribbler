use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    time::SystemTime,
};
use uuid::Uuid;

mod deadline;
mod document_target;
pub use document_target::{
    DocumentTarget, DocumentTargetCrossing, DocumentTargetProgress, DocumentTargetUnit,
};
mod history_review;
mod imported;
mod schedule;
pub use history_review::{HistoryGrouping, HistoryReviewOptions, HistoryUnit, MonthStatistic};
pub use imported::{ImportedSession, PriorSession, ResetPolicy, SparseDailyCounts, TargetOptions};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Unit {
    Words,
    Characters,
    Pages,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    #[default]
    AllWriting,
    IncludedWriting,
}

impl Scope {
    fn contains(self, document: &Document<'_>) -> bool {
        document.is_in_writing && (self == Self::AllWriting || document.included)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Goal {
    pub amount: u64,
    pub unit: Unit,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Counts {
    pub words: i64,
    pub characters: i64,
}

impl Counts {
    /// Uses the editor word count and counts Unicode scalar values for characters.
    pub fn from_text(text: &str) -> Self {
        Self {
            words: crate::writing::word_count(text) as i64,
            characters: text.chars().count() as i64,
        }
    }

    pub fn value(self, unit: Unit) -> Option<i64> {
        match unit {
            Unit::Words => Some(self.words),
            Unit::Characters => Some(self.characters),
            Unit::Pages => None,
        }
    }

    fn addition(self, other: Self) -> Self {
        Self {
            words: self.words.saturating_add(other.words),
            characters: self.characters.saturating_add(other.characters),
        }
    }

    fn nonnegative(self) -> Self {
        Self {
            words: self.words.max(0),
            characters: self.characters.max(0),
        }
    }

    fn difference(self, before: Self) -> Self {
        Self {
            words: self.words - before.words,
            characters: self.characters - before.characters,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Document<'a> {
    pub id: Uuid,
    pub text: &'a str,
    pub is_in_writing: bool,
    pub included: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Session {
    pub id: Uuid,
    pub started_at: SystemTime,
    pub ended_at: Option<SystemTime>,
    pub counts: Counts,
}

impl Session {
    fn new(started_at: SystemTime) -> Self {
        Self {
            id: Uuid::new_v4(),
            started_at,
            ended_at: None,
            counts: Counts::default(),
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Statistics {
    pub writing: Counts,
    pub session: Counts,
    pub item_counts: HashMap<Uuid, Counts>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct DailyCounts {
    pub draft: Counts,
    pub elsewhere: Counts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cumulative_draft: Option<Counts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_target: Option<HistoryTarget>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct HistoryTarget {
    pub amount: i64,
    pub unit: HistoryTargetUnit,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HistoryTargetUnit {
    Words,
    Characters,
    Pages,
}

#[derive(Clone, Debug, Deserialize, Eq, Serialize)]
pub struct WritingProgress {
    pub scope: Scope,
    pub writing_goal: Option<Goal>,
    pub session_goal: Option<Goal>,
    #[serde(skip)]
    calculated_session_goal: Option<Goal>,
    pub item_goals: HashMap<Uuid, Goal>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    document_thresholds: HashMap<Uuid, document_target::Thresholds>,
    pub current_session: Session,
    pub history: Vec<Session>,
    #[serde(default)]
    pub count_anywhere: bool,
    #[serde(default = "default_allow_negatives")]
    allow_negatives: bool,
    #[serde(default)]
    pub daily_history: BTreeMap<String, DailyCounts>,
    #[serde(default)]
    pub target_options: TargetOptions,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_session: Option<ImportedSession>,
    #[serde(default, skip_serializing_if = "schedule::Schedule::is_empty")]
    schedule: schedule::Schedule,
    #[serde(skip)]
    scheduled_rollover_pending: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub imported_daily_history: BTreeMap<String, Vec<SparseDailyCounts>>,
    #[serde(default, skip_serializing_if = "HistoryReviewOptions::is_default")]
    pub history_review: HistoryReviewOptions,
}

impl PartialEq for WritingProgress {
    fn eq(&self, other: &Self) -> bool {
        // Project comparisons use persisted state. A derived goal and an undelivered
        // notification cannot differ from the saved file because neither is stored.
        self.scope == other.scope
            && self.writing_goal == other.writing_goal
            && self.session_goal == other.session_goal
            && self.item_goals == other.item_goals
            && self.document_thresholds == other.document_thresholds
            && self.current_session == other.current_session
            && self.history == other.history
            && self.count_anywhere == other.count_anywhere
            && self.allow_negatives == other.allow_negatives
            && self.daily_history == other.daily_history
            && self.target_options == other.target_options
            && self.imported_session == other.imported_session
            && self.schedule == other.schedule
            && self.imported_daily_history == other.imported_daily_history
            && self.history_review == other.history_review
    }
}

fn default_allow_negatives() -> bool {
    true
}

impl Default for WritingProgress {
    fn default() -> Self {
        Self::new()
    }
}

impl WritingProgress {
    pub fn new() -> Self {
        Self::started_at(SystemTime::now())
    }

    pub fn started_at(started_at: SystemTime) -> Self {
        Self {
            scope: Scope::default(),
            writing_goal: None,
            session_goal: None,
            calculated_session_goal: None,
            item_goals: HashMap::new(),
            document_thresholds: HashMap::new(),
            current_session: Session::new(started_at),
            history: Vec::new(),
            count_anywhere: false,
            allow_negatives: default_allow_negatives(),
            daily_history: BTreeMap::new(),
            target_options: TargetOptions::default(),
            imported_session: None,
            schedule: schedule::Schedule::default(),
            scheduled_rollover_pending: false,
            imported_daily_history: BTreeMap::new(),
            history_review: HistoryReviewOptions::default(),
        }
    }

    /// Item counts cover all supplied documents. The writing total uses the selected scope.
    pub fn statistics(&self, documents: &[Document<'_>]) -> Statistics {
        let mut result = Statistics {
            session: self.current_session.counts,
            ..Statistics::default()
        };
        for document in documents {
            if let std::collections::hash_map::Entry::Vacant(entry) =
                result.item_counts.entry(document.id)
            {
                let counts = Counts::from_text(document.text);
                entry.insert(counts);
                if self.scope.contains(document) {
                    result.writing = result.writing.addition(counts);
                }
            }
        }
        result
    }

    pub fn allows_negatives(&self) -> bool {
        self.allow_negatives
    }

    pub fn set_allow_negatives(&mut self, allow: bool) {
        self.allow_negatives = allow;
        if !allow {
            self.current_session.counts = self.current_session.counts.nonnegative();
        }
    }

    pub fn reset_session_count(&mut self) {
        if let Some(settings) = &mut self.imported_session {
            settings.pending_first_open = false;
            self.current_session.started_at = SystemTime::now();
        }
        self.current_session.counts = Counts::default();
    }

    /// Records writing history and returns whether the edit counted toward the session.
    pub fn record_edit(&mut self, previous: &Document<'_>, updated: &Document<'_>) -> bool {
        self.record_edit_at(previous, updated, SystemTime::now(), imported::local_offset)
    }

    fn record_edit_at(
        &mut self,
        previous: &Document<'_>,
        updated: &Document<'_>,
        now: SystemTime,
        offset: impl Fn(time::OffsetDateTime) -> time::UtcOffset,
    ) -> bool {
        if previous.id != updated.id || previous.text == updated.text {
            return false;
        }

        let difference =
            Counts::from_text(updated.text).difference(Counts::from_text(previous.text));
        let in_draft = updated.is_in_writing && updated.included;
        self.refresh_session(now, offset);
        // Native activity retains its existing UTC buckets. Imported rows are keyed
        // by the literal calendar dates from the external package.
        let today = time::OffsetDateTime::from(now).date().to_string();
        if let Some(row) = self
            .imported_daily_history
            .get_mut(&today)
            .and_then(|rows| rows.last_mut())
        {
            row.record(in_draft, difference);
        } else {
            let day = self.daily_history.entry(today).or_default();
            let bucket = if in_draft {
                &mut day.draft
            } else {
                &mut day.elsewhere
            };
            *bucket = bucket.addition(difference);
        }

        if !in_draft && !self.count_anywhere {
            return false;
        }
        let session = &mut self.current_session.counts;
        *session = session.addition(difference);
        if !self.allow_negatives {
            *session = session.nonnegative();
        }
        true
    }

    pub fn dated_history(&self) -> impl Iterator<Item = (&str, DailyCounts)> {
        self.daily_history
            .iter()
            .map(|(date, row)| (date.as_str(), row.clone()))
            .chain(
                self.imported_daily_history.iter().flat_map(|(date, rows)| {
                    rows.iter().map(|row| (date.as_str(), row.displayed()))
                }),
            )
    }

    fn refresh_session(
        &mut self,
        now: SystemTime,
        offset: impl Fn(time::OffsetDateTime) -> time::UtcOffset,
    ) {
        if self
            .imported_session
            .as_ref()
            .is_some_and(|settings| settings.pending_first_open)
        {
            self.open_session_with_offset(now, offset);
        } else {
            self.check_session_schedule_with_offset(now, offset);
        }
    }

    /// Archives the current session and immediately starts the next session.
    pub fn finish_session(&mut self, at: SystemTime) -> Session {
        self.refresh_session(at, imported::local_offset);
        let boundary = at.max(self.current_session.started_at);
        let mut completed = std::mem::replace(&mut self.current_session, Session::new(boundary));
        completed.ended_at = Some(boundary);
        self.history.push(completed.clone());
        completed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    fn document(text: &str, is_in_writing: bool, included: bool) -> Document<'_> {
        Document {
            id: Uuid::new_v4(),
            text,
            is_in_writing,
            included,
        }
    }

    #[test]
    fn eligible_edits_raise_goals_with_distinct_item_project_and_session_totals() {
        let mut progress = WritingProgress::new();
        let old = document("Alpha beta.", true, true);
        let edited = Document {
            text: "Alpha beta. Gamma.",
            ..old
        };
        let writing_goal = Goal {
            amount: 100,
            unit: Unit::Words,
        };
        let session_goal = Goal {
            amount: 60,
            unit: Unit::Characters,
        };
        let item_goal = Goal {
            amount: 40,
            unit: Unit::Words,
        };
        progress.writing_goal = Some(writing_goal);
        progress.session_goal = Some(session_goal);
        progress.item_goals.insert(old.id, item_goal);

        assert!(progress.record_edit(&old, &edited));
        let statistics = progress.statistics(&[edited, document("Another item.", true, true)]);
        assert_eq!(statistics.writing.value(writing_goal.unit), Some(5));
        assert_eq!(statistics.session.value(session_goal.unit), Some(7));
        assert_eq!(statistics.session.words, 1);
        assert_eq!(
            statistics.item_counts[&old.id].value(item_goal.unit),
            Some(3)
        );
        assert_eq!(progress.item_goals[&old.id].amount, 40);
    }

    #[test]
    fn draft_scope_and_session_eligibility_exclude_uncompiled_edits() {
        let mut progress = WritingProgress::default();
        let included = document("Alpha beta.", true, true);
        let excluded = document("Notes.", true, false);
        let research = document("Research.", false, true);
        assert_eq!(
            progress
                .statistics(&[included, excluded, research])
                .writing
                .words,
            3
        );

        progress.scope = Scope::IncludedWriting;
        let updated = Document {
            text: "Many more notes.",
            ..excluded
        };
        assert!(!progress.record_edit(&excluded, &updated));
        assert!(!progress.record_edit(&included, &updated));
        assert!(!progress.record_edit(&included, &included));
        let statistics = progress.statistics(&[included, updated, research, included]);
        assert_eq!(statistics.writing.words, 2);
        assert_eq!(statistics.session, Counts::default());
        assert_eq!(statistics.item_counts[&excluded.id].words, 3);
        assert_eq!(statistics.item_counts[&research.id].words, 1);
    }

    #[test]
    fn negative_session_delta_survives_rollover() {
        let started = UNIX_EPOCH + Duration::from_secs(120);
        let ended = started + Duration::from_secs(60);
        let mut progress = WritingProgress::started_at(started);
        let previous = document("Alpha beta.", true, true);
        let edited = Document {
            text: "Alpha.",
            ..previous
        };
        assert!(progress.record_edit(&previous, &edited));
        assert_eq!(
            progress.statistics(&[edited]).session,
            Counts {
                words: -1,
                characters: -5
            }
        );

        let completed = progress.finish_session(ended);
        assert_eq!(completed.started_at, started);
        assert_eq!(completed.ended_at, Some(ended));
        assert_eq!(completed.counts.words, -1);
        assert_eq!(progress.history, std::slice::from_ref(&completed));
        assert_ne!(progress.current_session.id, completed.id);
        assert_eq!(progress.current_session.started_at, ended);
        assert_eq!(progress.current_session.counts, Counts::default());
        assert_eq!(progress.statistics(&[edited]).writing.words, 1);
    }

    #[test]
    fn legacy_progress_loads_without_new_session_settings_or_daily_history() {
        let mut previous = WritingProgress::started_at(UNIX_EPOCH);
        previous.scope = Scope::IncludedWriting;
        previous.current_session.counts = Counts {
            words: -3,
            characters: -10,
        };
        previous.finish_session(UNIX_EPOCH + Duration::from_secs(60));
        previous.current_session.counts = Counts {
            words: -1,
            characters: -5,
        };
        let mut stored = serde_json::to_value(&previous).unwrap();
        let fields = stored.as_object_mut().unwrap();
        for field in ["count_anywhere", "allow_negatives", "daily_history"] {
            fields.remove(field).unwrap();
        }
        let loaded: WritingProgress = serde_json::from_value(stored).unwrap();
        assert_eq!(loaded, previous);
        assert!(loaded.allows_negatives());
        assert!(!loaded.count_anywhere);
        assert!(loaded.daily_history.is_empty());
    }

    #[test]
    fn word_and_character_boundaries_are_deterministic() {
        assert_eq!(
            Counts::from_text("!Don’t stop 🐝!"),
            Counts {
                words: 2,
                characters: 14
            }
        );
        assert_eq!(Counts::from_text("one-two 42").words, 2);
        assert_eq!(Counts::from_text("👨‍👩‍👧‍👦").characters, 7);
        assert_eq!(Counts::from_text(""), Counts::default());
    }
}
