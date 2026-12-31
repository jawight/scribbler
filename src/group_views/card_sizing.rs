use serde::{Deserialize, Serialize};

use crate::organization::CardArrangement;

pub const MIN_CARD_WIDTH: u32 = 100;
pub const MAX_CARD_WIDTH: u32 = 750;
const ZOOM_STEP: u32 = 25;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CardRatio {
    FiveByTwo,
    FiveByThree,
    #[default]
    SixByFour,
    FiveByFour,
    FiveByFive,
    FiveBySix,
    FiveBySeven,
    FiveByEight,
    FiveByNine,
    Legacy,
}

impl CardRatio {
    pub const ALL: [Self; 9] = [
        Self::FiveByTwo,
        Self::FiveByThree,
        Self::SixByFour,
        Self::FiveByFour,
        Self::FiveByFive,
        Self::FiveBySix,
        Self::FiveBySeven,
        Self::FiveByEight,
        Self::FiveByNine,
    ];

    pub fn stop(self) -> usize {
        Self::ALL
            .iter()
            .position(|ratio| *ratio == self)
            .unwrap_or(2)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::FiveByTwo => "5 × 2",
            Self::FiveByThree => "5 × 3",
            Self::SixByFour => "6 × 4",
            Self::FiveByFour => "5 × 4",
            Self::FiveByFive => "5 × 5",
            Self::FiveBySix => "5 × 6",
            Self::FiveBySeven => "5 × 7",
            Self::FiveByEight => "5 × 8",
            Self::FiveByNine => "5 × 9",
            Self::Legacy => "9 × 5",
        }
    }

    pub fn height(self, width: u32) -> u32 {
        let (numerator, denominator) = match self {
            Self::FiveByTwo => (2, 5),
            Self::FiveByThree => (3, 5),
            Self::SixByFour => (6666, 10000),
            Self::FiveByFour => (4, 5),
            Self::FiveByFive => (5, 5),
            Self::FiveBySix => (6, 5),
            Self::FiveBySeven => (7, 5),
            Self::FiveByEight => (8, 5),
            Self::FiveByNine => (9, 5),
            Self::Legacy => (5, 9),
        };
        let height = (u64::from(width) * numerator + denominator / 2) / denominator;
        u32::try_from(height).unwrap_or(u32::MAX)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct CardSizing {
    pub width: u32,
    pub ratio: CardRatio,
    pub cards_across: u32,
    pub fit_editor: bool,
    pub spacing: u32,
}

impl Default for CardSizing {
    fn default() -> Self {
        Self {
            width: 300,
            ratio: CardRatio::default(),
            cards_across: 0,
            fit_editor: false,
            spacing: 8,
        }
    }
}

impl CardSizing {
    pub(super) fn legacy() -> Self {
        Self {
            width: super::CARD_SIZE[0],
            ratio: CardRatio::Legacy,
            ..Self::default()
        }
    }

    pub(super) fn bounded(mut self) -> Self {
        self.width = self.width.clamp(MIN_CARD_WIDTH, MAX_CARD_WIDTH);
        self.cards_across = self.cards_across.min(12);
        self.spacing = self.spacing.min(48);
        self
    }

    pub fn automatic_fit(self, arrangement: CardArrangement) -> bool {
        arrangement == CardArrangement::Linear && self.fit_editor && self.cards_across != 0
    }

    pub fn zoom(&mut self, zoom_in: bool) {
        let width = self.width.clamp(MIN_CARD_WIDTH, MAX_CARD_WIDTH);
        let next = if zoom_in {
            (width / ZOOM_STEP + 1) * ZOOM_STEP
        } else {
            (width - 1) / ZOOM_STEP * ZOOM_STEP
        };
        self.width = next.clamp(MIN_CARD_WIDTH, MAX_CARD_WIDTH);
    }
}
