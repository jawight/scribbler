use super::*;
use unique_items::Plan;

pub(super) fn side(side: Side) -> unique_items::Side {
    match side {
        Side::Desktop => unique_items::Side::Desktop,
        Side::Mobile => unique_items::Side::Mobile,
    }
}

pub(super) fn conflict_date() -> String {
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::{NSDate, NSDateFormatter, NSDateFormatterStyle};
        objc2::rc::autoreleasepool(|_| {
            NSDateFormatter::localizedStringFromDate_dateStyle_timeStyle(
                &NSDate::now(),
                NSDateFormatterStyle::ShortStyle,
                NSDateFormatterStyle::ShortStyle,
            )
            .to_string()
        })
    }
    #[cfg(not(target_os = "macos"))]
    time::OffsetDateTime::now_utc().to_string()
}

pub(super) fn materialize(
    plan: &Plan,
    originals: &mut Originals,
    mut reconciled: HashMap<Uuid, Item>,
) -> io::Result<Vec<Item>> {
    fn build(
        id: Uuid,
        plan: &Plan,
        originals: &mut Originals,
        reconciled: &mut HashMap<Uuid, Item>,
        used: &mut HashSet<Uuid>,
    ) -> io::Result<Item> {
        if !used.insert(id) {
            return Err(invalid("The reconciled hierarchy repeats an item."));
        }
        let record = &plan.items[&id];
        let item = match reconciled.remove(&id) {
            Some(item) => item,
            None => match (&record.record, record.payload) {
                (RecordSource::Conflicts, _) => Item::new("Conflicts", Kind::Folder),
                (RecordSource::ConflictDate(title), _) => Item::new(title, Kind::Folder),
                (RecordSource::Untracked, PayloadSource::Incoming(id))
                | (RecordSource::Desktop(_), PayloadSource::Incoming(id)) => originals
                    .untracked
                    .remove(&id)
                    .ok_or_else(|| invalid("An incoming recovery record is missing."))?,
                (RecordSource::Desktop(id), PayloadSource::Desktop(_)) => originals
                    .desktop
                    .remove(id)
                    .ok_or_else(|| invalid("A desktop recovery record is missing."))?,
                (RecordSource::Mobile(id), PayloadSource::Incoming(_) | PayloadSource::None) => {
                    originals
                        .mobile
                        .remove(id)
                        .ok_or_else(|| invalid("A mobile recovery record is missing."))?
                }
                _ => {
                    return Err(invalid(
                        "The reconciled hierarchy has an unsupported item source.",
                    ));
                }
            },
        };
        let mut item = item;
        item.id = id;
        item.children = record
            .children
            .iter()
            .map(|&id| build(id, plan, originals, reconciled, used))
            .collect::<io::Result<_>>()?;
        Ok(item)
    }

    let mut used = HashSet::new();
    let items = plan
        .roots
        .iter()
        .map(|&id| build(id, plan, originals, &mut reconciled, &mut used))
        .collect::<io::Result<Vec<_>>>()?;
    if used.len() != plan.items.len() {
        return Err(invalid("The reconciled hierarchy has unattached items."));
    }
    Ok(items)
}
