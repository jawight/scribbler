use crate::print::{PageLayout, PageMargins};

use std::{io::Cursor, path::Path};

use plist::{Dictionary, Value};
use roxmltree::Node;

use super::{child, read_member};

pub(super) fn read(root: &Path, tree: Node<'_, '_>, warnings: &mut Vec<String>) -> PageLayout {
    let mut layout = PageLayout::default();
    if let Some(settings) = child(tree, "PrintSettings") {
        let landscape = match settings.attribute("Orientation") {
            Some("Landscape") => true,
            Some("Portrait") | None => false,
            Some(_) => {
                warnings.push("Could not read the Page Setup paper orientation.".into());
                false
            }
        };
        let [width, height] = if let Some(size) = settings.attribute("PaperSize") {
            let dimensions = size
                .split_once(',')
                .filter(|(_, height)| !height.contains(','));
            let [width, height] = dimensions.map_or([None; 2], |(width, height)| {
                [width, height].map(|value| value.trim().parse().ok().and_then(millipoints))
            });
            if width.is_none() || height.is_none() {
                warnings.push("Could not read the complete Page Setup paper size.".into());
            }
            [width, height]
        } else {
            [None; 2]
        };
        set_paper(&mut layout, width, height, landscape);
    }

    let file = root.join("Settings/pagesetup.plist");
    let margins = match read_member(root, &file) {
        Ok(Some(data)) => match Value::from_reader(Cursor::new(data)) {
            Ok(Value::Dictionary(settings)) => read_margins(&settings, warnings),
            _ => {
                warnings.push("Could not read the Page Setup margin settings.".into());
                PageMargins::uniform(72)
            }
        },
        Ok(None) => PageMargins::uniform(72),
        Err(error) => {
            warnings.push(format!(
                "Could not read the Page Setup margin settings. {error}"
            ));
            PageMargins::uniform(72)
        }
    };
    if set_margins(&mut layout, margins) {
        warnings.push("Reduced the Page Setup margins to fit the paper.".into());
    }
    layout
}

fn read_margins(settings: &Dictionary, warnings: &mut Vec<String>) -> PageMargins {
    let points_per_unit: f64 = match settings.get("SCRPageLayoutMarginUnitsKey") {
        None => 72.0 / 2.54,
        Some(unit) => match unit.as_signed_integer() {
            Some(0) => 72.0 / 2.54,
            Some(1) => 72.0,
            Some(2) => 12.0,
            Some(3) => 1.0,
            _ => {
                warnings.push("Could not read the Page Setup margin unit.".into());
                return PageMargins::uniform(72);
            }
        },
    };
    let mut edge = |key, name| {
        let Some(value) = settings.get(key) else {
            return (2.54 * points_per_unit).round() as u16;
        };
        let numeric = value
            .as_real()
            .or_else(|| value.as_signed_integer().map(|value| value as f64))
            .or_else(|| value.as_unsigned_integer().map(|value| value as f64));
        match numeric.map(|value| value * points_per_unit) {
            Some(points) if points.is_finite() && points >= 0.0 => {
                if points.round() > f64::from(u16::MAX) {
                    warnings.push(format!(
                        "Reduced the Page Setup {name} margin to the supported range."
                    ));
                }
                points.round() as u16
            }
            _ => {
                warnings.push(format!("Could not read the Page Setup {name} margin."));
                72
            }
        }
    };
    PageMargins {
        top: edge("SCRPageLayoutTopMarginKey", "top"),
        right: edge("SCRPageLayoutRightMarginKey", "right"),
        bottom: edge("SCRPageLayoutBottomMarginKey", "bottom"),
        left: edge("SCRPageLayoutLeftMarginKey", "left"),
    }
}

fn millipoints(points: f64) -> Option<u32> {
    let value = (points * 1000.0).round();
    (24_000.0 < value && value <= f64::from(u32::MAX)).then_some(value as u32)
}

fn set_paper(layout: &mut PageLayout, width: Option<u32>, height: Option<u32>, landscape: bool) {
    layout.landscape = landscape;
    if width.is_none() && height.is_none() {
        return;
    }
    let (standard_width, standard_height) = layout.dimensions();
    let width = width.unwrap_or((standard_width * 1000.0) as u32);
    let height = height.unwrap_or((standard_height * 1000.0) as u32);
    // The source dimensions already include orientation. PageLayout stores
    // portrait dimensions and applies orientation when resolving the sheet.
    layout.paper_size_millipoints = Some(if landscape {
        [height, width]
    } else {
        [width, height]
    });
}

fn set_margins(layout: &mut PageLayout, margins: PageMargins) -> bool {
    if margins != PageMargins::uniform(layout.margin_points) {
        layout.margins = Some(margins);
    }
    let [top, right, bottom, left] = layout.fitted_margins().map(|value| value.floor() as u16);
    let fitted = PageMargins {
        top,
        right,
        bottom,
        left,
    };
    if fitted == margins {
        return false;
    }
    layout.margins = Some(fitted);
    true
}
