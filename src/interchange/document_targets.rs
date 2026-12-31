use roxmltree::Node;
use uuid::Uuid;

use crate::progress::{DocumentTarget, DocumentTargetUnit, WritingProgress};

use super::{child, text};

pub(super) fn read(
    group: Node<'_, '_>,
    progress: &mut Option<WritingProgress>,
    warnings: &mut Vec<String>,
) {
    for item in group
        .children()
        .filter(|node| node.has_tag_name("BinderItem"))
    {
        if item.attribute("Type") == Some("Text")
            && let Some(target) =
                child(item, "TextSettings").and_then(|settings| child(settings, "Target"))
        {
            // The Binder has already passed import validation.
            let id = Uuid::parse_str(item.attribute("UUID").unwrap()).unwrap();
            let target = read_target(item, id, target, warnings);
            if target != DocumentTarget::default() {
                progress
                    .get_or_insert_with(WritingProgress::new)
                    .set_document_target(id, target);
            }
        }
        if let Some(children) = child(item, "Children") {
            read(children, progress, warnings);
        }
    }
}

fn read_target(
    item: Node<'_, '_>,
    id: Uuid,
    target: Node<'_, '_>,
    warnings: &mut Vec<String>,
) -> DocumentTarget {
    let mut invalid_fields = Vec::new();
    let mut count = |field, raw: Option<&str>| {
        let Some(raw) = raw else { return 0 };
        if let Ok(value) = raw.trim().parse::<u64>() {
            value
        } else {
            invalid_fields.push(field);
            0
        }
    };
    let goal = count(
        "Goal",
        target.text().filter(|value| !value.trim().is_empty()),
    );
    let minimum = count("Min", target.attribute("Min"));
    let allowance = count("Buffer", target.attribute("Buffer"));

    let mut flag = |field| match target.attribute(field) {
        Some(raw) if raw.eq_ignore_ascii_case("Yes") => true,
        Some(raw) if raw.eq_ignore_ascii_case("No") => false,
        None => false,
        Some(_) => {
            invalid_fields.push(field);
            false
        }
    };
    let show_allowance = flag("ShowBuffer");
    let show_overrun = if target.attribute("ShowOverrun").is_some() {
        flag("ShowOverrun")
    } else {
        flag("AllowOver")
    };
    let notify = flag("Notify");

    if !invalid_fields.is_empty() {
        let title = text(item, "Title").unwrap_or_default();
        warnings.push(format!(
            "Set invalid document target fields to defaults for {title:?} ({id}): {}.",
            invalid_fields.join(", ")
        ));
    }
    DocumentTarget {
        goal,
        unit: if target.attribute("Type") == Some("Characters") {
            DocumentTargetUnit::Characters
        } else {
            DocumentTargetUnit::Words
        },
        minimum,
        allowance,
        show_allowance,
        show_overrun,
        notify,
    }
}
