use plist::{Dictionary, Value, stream::Event};

pub(crate) fn read_dictionary(
    events: impl Iterator<Item = Result<Event<'static>, plist::Error>>,
    max_bytes: u64,
) -> Option<Dictionary> {
    // Reused binary references can inflate the decoded list beyond the file size.
    let mut depth = 0_usize;
    let mut expanded = 0_usize;
    let mut limited = false;
    let events = events
        .enumerate()
        .take_while(|(index, event)| {
            match event {
                Ok(Event::StartArray(_) | Event::StartDictionary(_)) => depth += 1,
                Ok(Event::EndCollection) => depth = depth.saturating_sub(1),
                Ok(Event::Data(value)) => expanded += value.len(),
                Ok(Event::String(value)) => expanded += value.len(),
                _ => {}
            }
            limited = *index >= 100_000 || depth > 64 || expanded as u64 > max_bytes;
            !limited
        })
        .map(|(_, event)| event);
    let value = Value::from_events(events).ok();
    if limited {
        return None;
    }
    value?.into_dictionary()
}
