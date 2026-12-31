use std::{
    io::{Cursor, Read},
    path::Path,
};

use plist::{Dictionary, stream::Reader};
use roxmltree::Document;

use crate::group_views::{CardRatio, CardSizing, MAX_CARD_WIDTH, MIN_CARD_WIDTH};

use super::{bounded_plist::read_dictionary, child, member_exists, open_regular, text};

const MAX_SETTINGS_BYTES: u64 = 4 * 1024 * 1024;

pub(super) fn read(root: &Path) -> [CardSizing; 2] {
    let widths = settings_bytes(root, "Settings/ui.plist")
        .and_then(|bytes| read_dictionary(Reader::new(Cursor::new(bytes)), MAX_SETTINGS_BYTES))
        .unwrap_or_default();
    let common = settings_bytes(root, "Settings/ui-common.xml");
    let modern = common
        .as_deref()
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .and_then(|xml| Document::parse(xml).ok());

    let (shared_width, shared_ratio) = if modern.is_none() {
        (
            number(&widths, "defaultCardSpacing").and_then(card_width),
            legacy_ratio(&widths, "indexCardHeightRatio"),
        )
    } else {
        (None, None)
    };

    [
        (
            "Editor1",
            "mainDocumentEditor.cardWidth",
            "mainDocumentEditor.cardRatio",
        ),
        (
            "Editor2",
            "supportingDocumentEditor.cardWidth",
            "supportingDocumentEditor.cardRatio",
        ),
    ]
    .map(|(editor, width_key, ratio_key)| {
        let width = shared_width.or_else(|| number(&widths, width_key).and_then(card_width));
        let ratio = match &modern {
            Some(document) => {
                let root = document.root_element();
                root.has_tag_name("UIStates")
                    .then(|| child(root, "Editors"))
                    .flatten()
                    .and_then(|editors| child(editors, editor))
                    .and_then(|editor| child(editor, "Corkboard"))
                    .and_then(|board| text(board, "CardHeightRatio"))
                    .and_then(|value| value.trim().parse().ok())
                    .and_then(card_ratio)
            }
            None => shared_ratio.or_else(|| legacy_ratio(&widths, ratio_key)),
        };
        let defaults = CardSizing::default();
        CardSizing {
            width: width.unwrap_or(defaults.width),
            ratio: ratio.unwrap_or(defaults.ratio),
            ..defaults
        }
    })
}

fn settings_bytes(root: &Path, name: &str) -> Option<Vec<u8>> {
    let path = root.join(name);
    if !member_exists(root, &path).ok()? {
        return None;
    }
    let mut bytes = Vec::new();
    open_regular(&path)
        .ok()?
        .take(MAX_SETTINGS_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_SETTINGS_BYTES).then_some(bytes)
}

fn number(settings: &Dictionary, key: &str) -> Option<f64> {
    let value = settings.get(key)?;
    value
        .as_real()
        .or_else(|| value.as_signed_integer().map(|value| value as f64))
        .or_else(|| value.as_unsigned_integer().map(|value| value as f64))
}

fn card_width(value: f64) -> Option<u32> {
    (f64::from(MIN_CARD_WIDTH)..=f64::from(MAX_CARD_WIDTH))
        .contains(&value)
        .then(|| value.round() as u32)
}

fn legacy_ratio(settings: &Dictionary, key: &str) -> Option<CardRatio> {
    card_ratio(number(settings, key)? / 5.0)
}

fn card_ratio(value: f64) -> Option<CardRatio> {
    use CardRatio::*;
    [
        (0.4, FiveByTwo),
        (0.6, FiveByThree),
        (0.6666, SixByFour),
        (0.8, FiveByFour),
        (1.0, FiveByFive),
        (1.2, FiveBySix),
        (1.4, FiveBySeven),
        (1.6, FiveByEight),
        (1.8, FiveByNine),
    ]
    .into_iter()
    // Accept representation at single precision without snapping intermediate ratios.
    .find(|(stop, _)| (value - stop).abs() <= stop * f64::from(f32::EPSILON))
    .map(|(_, ratio)| ratio)
}
