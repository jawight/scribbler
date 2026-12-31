use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct HistoryReviewOptions {
    pub grouping: HistoryGrouping,
    pub unit: HistoryUnit,
    pub statistic: MonthStatistic,
}

impl HistoryReviewOptions {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HistoryGrouping {
    #[default]
    MonthsAndDays,
    MonthsOnly,
    DaysOnly,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HistoryUnit {
    #[default]
    Words,
    Characters,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MonthStatistic {
    #[default]
    Average,
    Minimum,
    Maximum,
}
