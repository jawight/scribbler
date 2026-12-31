use std::borrow::Cow;

use crate::{
    metadata::{FieldValue, choice_name},
    project::{Item, Project, parent_of},
};

pub(super) fn supports_link_target(tag: &str) -> bool {
    matches!(
        tag,
        "title"
            | "title_no_spaces"
            | "parenttitle"
            | "parenttitle_no_spaces"
            | "label"
            | "status"
            | "keywords"
            | "synopsis"
            | "subDocCount"
            | "descendantCount"
    ) || tag.starts_with("custom:")
}

pub(super) fn resolve<'a>(project: &'a Project, item: &'a Item, tag: &str) -> Option<Cow<'a, str>> {
    let parent = || parent_of(&project.items, item.id);
    let value = match tag {
        "title" => Cow::Borrowed(item.title.as_str()),
        "parenttitle" => Cow::Borrowed(parent().map_or("", |item| &item.title)),
        "title_no_spaces" => without_whitespace(&item.title),
        "parenttitle_no_spaces" => without_whitespace(parent().map_or("", |item| &item.title)),
        "position" => position(project, item),
        "parentposition" | "PARENTPOSITION" => {
            parent().map_or(Cow::Borrowed(""), |item| position(project, item))
        }
        "label" => Cow::Borrowed(project.metadata.label_name(item).unwrap_or_default()),
        "status" => Cow::Borrowed(project.metadata.status_name(item).unwrap_or_default()),
        "synopsis" => Cow::Borrowed(item.synopsis.as_deref().unwrap_or_default()),
        "keywords" => Cow::Owned(
            project
                .organization_state
                .iter()
                .flat_map(|state| state.item_keywords(item.id))
                .map(|keyword| keyword.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        ),
        "linecount" => Cow::Owned(item.text.lines().count().to_string()),
        "docTarget" => project
            .targets
            .as_ref()
            .and_then(|targets| targets.item_goals.get(&item.id))
            .map_or(Cow::Borrowed(""), |goal| {
                Cow::Owned(goal.amount.to_string())
            }),
        "subDocCount" => Cow::Owned(item.children.len().to_string()),
        "descendantCount" => Cow::Owned(descendants(item).to_string()),
        "revision" => Cow::Owned((item.text_snapshots.len() + 1).to_string()),
        _ => custom_value(
            project,
            item,
            tag.strip_prefix("custom:")
                .filter(|name| !name.trim().is_empty())?,
        ),
    };
    Some(value)
}

fn position<'a>(project: &'a Project, item: &Item) -> Cow<'a, str> {
    parent_of(&project.items, item.id)
        .map_or(project.items.as_slice(), |parent| {
            parent.children.as_slice()
        })
        .iter()
        .position(|sibling| sibling.id == item.id)
        .map_or(Cow::Borrowed(""), |index| {
            Cow::Owned((index + 1).to_string())
        })
}

fn descendants(item: &Item) -> usize {
    item.children
        .iter()
        .map(|child| 1 + descendants(child))
        .sum()
}

fn without_whitespace(text: &str) -> Cow<'_, str> {
    if text.contains(char::is_whitespace) {
        Cow::Owned(text.chars().filter(|ch| !ch.is_whitespace()).collect())
    } else {
        Cow::Borrowed(text)
    }
}

fn custom_value<'a>(project: &'a Project, item: &'a Item, name: &str) -> Cow<'a, str> {
    let Some(field) = project
        .metadata
        .fields
        .iter()
        .find(|field| field.name == name)
    else {
        return Cow::Borrowed("");
    };
    match item.metadata.custom.get(&field.id) {
        Some(FieldValue::Text(value) | FieldValue::Date(value)) => Cow::Borrowed(value),
        Some(FieldValue::Checkbox(value)) => Cow::Owned(value.to_string()),
        Some(FieldValue::List(id)) => {
            Cow::Borrowed(choice_name(&field.options, Some(*id)).unwrap_or_default())
        }
        None => Cow::Borrowed(""),
    }
}
