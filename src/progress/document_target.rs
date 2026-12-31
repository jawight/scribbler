use super::{Counts, Goal, Unit, WritingProgress};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DocumentTargetUnit {
    #[default]
    Words,
    Characters,
}

impl DocumentTargetUnit {
    pub fn label(self) -> &'static str {
        match self {
            Self::Words => "words",
            Self::Characters => "characters",
        }
    }

    pub fn count(self, counts: Counts) -> u64 {
        match self {
            Self::Words => counts.words.max(0) as u64,
            Self::Characters => counts.characters.max(0) as u64,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub(super) struct Thresholds {
    cleared_unit: DocumentTargetUnit,
    minimum: u64,
    allowance: u64,
    show_allowance: bool,
    show_overrun: bool,
    notify: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DocumentTarget {
    pub goal: u64,
    pub unit: DocumentTargetUnit,
    pub minimum: u64,
    pub allowance: u64,
    pub show_allowance: bool,
    pub show_overrun: bool,
    pub notify: bool,
}

impl WritingProgress {
    pub fn document_target(&self, id: Uuid) -> DocumentTarget {
        let thresholds = self
            .document_thresholds
            .get(&id)
            .copied()
            .unwrap_or_default();
        let (goal, unit) = match self.item_goals.get(&id) {
            Some(Goal {
                amount,
                unit: Unit::Words,
            }) => (*amount, DocumentTargetUnit::Words),
            Some(Goal {
                amount,
                unit: Unit::Characters,
            }) => (*amount, DocumentTargetUnit::Characters),
            _ => (0, thresholds.cleared_unit),
        };
        DocumentTarget {
            goal,
            unit,
            minimum: thresholds.minimum,
            allowance: thresholds.allowance,
            show_allowance: thresholds.show_allowance,
            show_overrun: thresholds.show_overrun,
            notify: thresholds.notify,
        }
    }

    pub fn set_document_target(&mut self, id: Uuid, target: DocumentTarget) {
        if target.goal > 0 {
            self.item_goals.insert(
                id,
                Goal {
                    amount: target.goal,
                    unit: match target.unit {
                        DocumentTargetUnit::Words => Unit::Words,
                        DocumentTargetUnit::Characters => Unit::Characters,
                    },
                },
            );
        } else {
            self.item_goals.remove(&id);
        }
        self.copy_document_thresholds(id, target);
    }

    pub(crate) fn copy_document_target(
        destination: &mut Option<Self>,
        source: Option<&Self>,
        original: Uuid,
        copied: Uuid,
    ) -> bool {
        let records = |progress: Option<&Self>, id| {
            progress.map_or((None, None), |progress| {
                (
                    progress.item_goals.get(&id).copied(),
                    progress.document_thresholds.get(&id).copied(),
                )
            })
        };
        let (goal, thresholds) = records(source, original);
        if (goal, thresholds) == records(destination.as_ref(), copied) {
            return false;
        }

        let destination = destination.get_or_insert_with(Default::default);
        if let Some(goal) = goal {
            destination.item_goals.insert(copied, goal);
        } else {
            destination.item_goals.remove(&copied);
        }
        if let Some(thresholds) = thresholds {
            destination.document_thresholds.insert(copied, thresholds);
        } else {
            destination.document_thresholds.remove(&copied);
        }
        true
    }

    pub(crate) fn copy_document_thresholds(&mut self, id: Uuid, target: DocumentTarget) {
        let thresholds = Thresholds {
            cleared_unit: if target.goal == 0 {
                target.unit
            } else {
                DocumentTargetUnit::default()
            },
            minimum: target.minimum,
            allowance: target.allowance,
            show_allowance: target.show_allowance,
            show_overrun: target.show_overrun,
            notify: target.notify,
        };
        if thresholds == Thresholds::default() {
            self.document_thresholds.remove(&id);
        } else {
            self.document_thresholds.insert(id, thresholds);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DocumentTargetProgress {
    pub fill: f32,
    pub minimum_marker: Option<f32>,
    pub goal_marker: Option<f32>,
    pub below_minimum: bool,
    pub overrun: Option<f32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DocumentTargetCrossing {
    GoalAchieved,
    UnderGoal,
    MaximumExceeded,
    BackInRange,
    MinimumAchieved,
    UnderMinimum,
}

impl DocumentTargetCrossing {
    pub fn label(self) -> &'static str {
        match self {
            Self::GoalAchieved => "Goal achieved",
            Self::UnderGoal => "Under goal",
            Self::MaximumExceeded => "Maximum exceeded",
            Self::BackInRange => "Back in target range",
            Self::MinimumAchieved => "Minimum achieved",
            Self::UnderMinimum => "Under minimum",
        }
    }
}

impl DocumentTarget {
    pub fn progress(self, count: u64) -> Option<DocumentTargetProgress> {
        DocumentTargetProgress::measure(
            count.into(),
            self.goal.into(),
            self.minimum.into(),
            self.allowance.into(),
            self.show_allowance,
            self.show_overrun,
        )
    }

    pub fn crossing(
        self,
        focused: bool,
        previous: u64,
        current: u64,
    ) -> Option<(DocumentTargetCrossing, u128)> {
        if !self.notify || !focused {
            return None;
        }
        DocumentTargetCrossing::between(
            previous.into(),
            current.into(),
            self.goal.into(),
            self.minimum.into(),
            self.allowance.into(),
        )
    }
}

impl DocumentTargetProgress {
    pub fn measure(
        count: u128,
        goal: u128,
        minimum: u128,
        allowance: u128,
        show_allowance: bool,
        show_overrun: bool,
    ) -> Option<Self> {
        if goal == 0 {
            return None;
        }
        let maximum = goal.saturating_add(allowance);
        let scale = if show_allowance { maximum } else { goal };
        let fraction = |value: u128| (value.min(scale) as f64 / scale as f64) as f32;
        let excess = count.saturating_sub(maximum);
        Some(Self {
            fill: fraction(count),
            minimum_marker: (minimum > 0).then(|| fraction(minimum.min(goal))),
            goal_marker: (show_allowance && allowance > 0).then(|| fraction(goal)),
            below_minimum: count < minimum,
            overrun: (show_overrun && excess > 0).then(|| fraction(excess)),
        })
    }
}

impl DocumentTargetCrossing {
    pub fn between(
        previous: u128,
        current: u128,
        goal: u128,
        minimum: u128,
        allowance: u128,
    ) -> Option<(Self, u128)> {
        use DocumentTargetCrossing::*;
        if goal == 0 || previous == current {
            return None;
        }
        let maximum = goal.saturating_add(allowance);
        if previous < goal && current >= goal {
            Some((GoalAchieved, goal))
        } else if previous >= goal && current < goal {
            Some((UnderGoal, goal))
        } else if previous <= maximum && current > maximum {
            Some((MaximumExceeded, maximum))
        } else if previous > maximum && current <= maximum {
            Some((BackInRange, maximum))
        } else if minimum > 0 && previous < minimum && current >= minimum {
            Some((MinimumAchieved, minimum))
        } else if minimum > 0 && previous >= minimum && current < minimum {
            Some((UnderMinimum, minimum))
        } else {
            None
        }
    }
}
