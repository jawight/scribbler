use super::{Command, Scope, eligible, permits_removing_text};
use crate::scrivenings;
use scribbler::{
    organization::ReferenceTarget,
    project::{Item, Project},
    rich_text::{RichText, TextLink},
};
use std::{collections::HashMap, ops::Range};
use uuid::Uuid;

fn links<'a>(item: &'a Item, range: &Range<usize>) -> impl Iterator<Item = &'a TextLink> {
    let range = range.clone();
    item.rich_text
        .iter()
        .flat_map(|rich| rich.links())
        .filter(move |link| {
            !range.is_empty()
                && range.start < link.range.end
                && link.range.start < range.end
                && matches!(link.target, ReferenceTarget::Item(_))
        })
}

pub(super) fn has_link(item: &Item, range: &Range<usize>) -> bool {
    links(item, range).next().is_some()
}

fn protected_label(label: &str) -> bool {
    let label = label.trim().to_ascii_lowercase();
    matches!(
        label.as_str(),
        "<$p>"
            | "<$hn>"
            | "<$title>"
            | "<$title_no_spaces>"
            | "<$parenttitle>"
            | "<$parenttitle_no_spaces>"
            | "<$label>"
            | "<$status>"
            | "<$keywords>"
            | "<$synopsis>"
            | "<$linecount>"
    ) || (label.ends_with('>') && (label.starts_with("<$custom:") || label.starts_with("<$img:")))
}

fn replacement_title(item: &Item) -> String {
    if item.title.trim().is_empty() {
        scrivenings::adaptive_title(item).chars().take(80).collect()
    } else {
        item.title.clone()
    }
}

struct Edit {
    range: Range<usize>,
    title: Option<String>,
}

pub(super) struct UpdatedBody {
    pub text: String,
    pub rich: RichText,
}

pub(super) fn stage(
    project: &Project,
    scopes: &[Scope],
    permits_change: impl Fn(Uuid, &Range<usize>) -> bool,
) -> Option<HashMap<Uuid, UpdatedBody>> {
    let mut bodies = HashMap::new();
    for scope in scopes {
        let item = project.get(scope.document)?;
        let mut edits = Vec::new();
        for link in links(item, &scope.range) {
            let label = item.text.get(link.range.clone())?;
            let ReferenceTarget::Item(destination) = link.target else {
                continue;
            };
            let title = if let Some(destination) = project.get(destination) {
                if protected_label(label) {
                    continue;
                }
                let title = replacement_title(destination);
                if title == label {
                    continue;
                }
                Some(title)
            } else {
                None
            };
            if !eligible(item)
                || !permits_change(scope.document, &link.range)
                || !permits_removing_text(item, Command::LinkTitles, &link.range)
            {
                return None;
            }
            edits.push(Edit {
                range: link.range.clone(),
                title,
            });
        }
        if edits.is_empty() {
            continue;
        }

        let mut text = item.text.clone();
        let mut rich = item.rich_text.as_ref()?.clone();
        for Edit { range, title } in edits.into_iter().rev() {
            if let Some(title) = title {
                // Exact reconciliation preserves the link object and its destination.
                if !rich.reconcile_edit(&text, range.clone(), &title) {
                    return None;
                }
                text.replace_range(range, &title);
            } else if !rich.remove_link(&range) {
                return None;
            }
        }
        rich.validate_ranges(&text);
        bodies.insert(scope.document, UpdatedBody { text, rich });
    }
    Some(bodies)
}
