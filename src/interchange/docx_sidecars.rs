use std::{borrow::Cow, fmt::Write};

use crate::{
    metadata::{FieldValue, choice_name},
    project::{Item, ItemTimestamp, Kind, Project, Snapshot},
};

pub(super) fn metadata_text(project: &Project, item: &Item) -> String {
    let label = project.metadata.label_name(item).unwrap_or_default();
    let status = project.metadata.status_name(item).unwrap_or_default();
    let keywords = project
        .organization_state
        .iter()
        .flat_map(|state| state.item_keywords(item.id))
        .map(|keyword| keyword.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let date = |timestamp: &Option<ItemTimestamp>| {
        timestamp
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_default()
    };
    let created = date(&item.created_at);
    let modified = date(&item.modified_at);
    let mut text = format!(
        "Created: {created}\nModified: {modified}\nLabel: {label}\nStatus: {status}\nKeywords: {keywords}\n"
    );
    for field in &project.metadata.fields {
        let value = match item.metadata.custom.get(&field.id) {
            Some(FieldValue::Text(value) | FieldValue::Date(value)) => {
                Cow::Borrowed(value.as_str())
            }
            Some(FieldValue::Checkbox(value)) => Cow::Owned(value.to_string()),
            Some(FieldValue::List(id)) => {
                Cow::Borrowed(choice_name(&field.options, Some(*id)).unwrap_or_default())
            }
            None => Cow::Borrowed(""),
        };
        writeln!(text, "{}: {value}", field.name).unwrap();
    }
    let synopsis = item.synopsis.as_deref().unwrap_or_default();
    writeln!(text, "\nSynopsis:\n{synopsis}").unwrap();
    text
}

pub(super) fn notes_document(item: &Item) -> Option<Item> {
    let notes = item.notes.as_ref().filter(|notes| !notes.is_empty())?;
    let mut document = Item::new(&item.title, Kind::Text);
    document.text.clone_from(notes);
    Some(document)
}

pub(super) fn snapshot_document(item: &Item, snapshot: &Snapshot) -> Item {
    let title = if snapshot.title.trim().is_empty() {
        &item.title
    } else {
        &snapshot.title
    };
    let mut document = Item::new(title, Kind::Text);
    document.id = snapshot.id;
    document.text.clone_from(&snapshot.text);
    document.rich_text.clone_from(&snapshot.rich_text);
    document.script.clone_from(&snapshot.script);
    document
}

pub(super) fn snapshot_name(snapshot: &Snapshot) -> String {
    let title = if snapshot.title.trim().is_empty() {
        "Snapshot"
    } else {
        &snapshot.title
    };
    match snapshot.captured_at_unix {
        Some(timestamp) => format!("{title} - {}", ItemTimestamp::UnixSeconds(timestamp)),
        None => title.into(),
    }
}
