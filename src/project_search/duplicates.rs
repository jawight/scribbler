use std::{cmp::Ordering, collections::HashMap};

use super::{
    Item, Project, SearchField, SearchOptions, custom_value, item_fields, keywords,
    manuscript_text,
};
use crate::rich_text::AnnotationKind;

pub(super) fn groups(
    project: &Project,
    items: &[&Item],
    options: &SearchOptions,
) -> Vec<Option<usize>> {
    let values: Vec<_> = items
        .iter()
        .map(|item| comparison_values(project, item, options))
        .collect();
    let mut postings: HashMap<(usize, &str), Vec<usize>> = HashMap::new();
    for (index, values) in values.iter().enumerate() {
        for (field, value) in values.iter().enumerate() {
            if let Some(value) = value.as_deref() {
                postings.entry((field, value)).or_default().push(index);
            }
        }
    }
    let mut groups = vec![None; items.len()];
    let mut next_group = 0;
    for (first, required) in values.iter().enumerate() {
        if groups[first].is_some() {
            continue;
        }
        // Every candidate must match the first item's populated fields. Start
        // with the least common value to avoid comparing unrelated items.
        let Some(candidates) = required
            .iter()
            .enumerate()
            .filter_map(|(field, value)| {
                value
                    .as_deref()
                    .and_then(|value| postings.get(&(field, value)))
            })
            .min_by_key(|candidates| candidates.len())
        else {
            continue;
        };
        let start = candidates.partition_point(|&candidate| candidate <= first);
        for &candidate in &candidates[start..] {
            if groups[candidate].is_none()
                && required
                    .iter()
                    .zip(&values[candidate])
                    .all(|(value, other)| value.is_none() || value == other)
            {
                groups[first] = Some(next_group);
                groups[candidate] = Some(next_group);
            }
        }
        if groups[first].is_some() {
            next_group += 1;
        }
    }
    groups
}

fn comparison_values(
    project: &Project,
    item: &Item,
    options: &SearchOptions,
) -> Vec<Option<String>> {
    let field = options.field;
    let manuscript = field.includes_text().then(|| manuscript_text(item));
    let mut fields = item_fields(
        item,
        manuscript.as_deref(),
        field,
        project.metadata.label_name(item),
        project.metadata.status_name(item),
    );
    // Manuscript, Synopsis, and Notes use Foundation's whitespace character
    // set (Unicode space separators and tab). It excludes line breaks.
    for field in &mut fields[1..=3] {
        *field = field.map(|value| value.trim_matches(mac_whitespace));
    }
    let normalize = |value: &str| normalize(value, options.case_sensitive);
    let mut values: Vec<_> = fields
        .into_iter()
        .map(|field| field.and_then(normalize))
        .collect();
    if field.includes_text() {
        let comments = item
            .rich_text
            .iter()
            .flat_map(|rich| rich.annotations())
            .filter(|annotation| annotation.kind == AnnotationKind::Comment)
            .map(|annotation| annotation.body.as_str());
        values.push(multivalue(comments, options.case_sensitive));
    }
    if matches!(field, SearchField::All | SearchField::Keywords) {
        values.push(multivalue(keywords(project, item), options.case_sensitive));
    }
    if let SearchField::Custom(id) = field {
        values.push(
            project
                .metadata
                .fields
                .iter()
                .find(|field| field.id == id)
                .and_then(|field| custom_value(field, item))
                .and_then(normalize),
        );
    }
    if matches!(field, SearchField::All | SearchField::SectionType) {
        values.push(project.section_name(item.id).and_then(normalize));
    }
    if field == SearchField::All {
        values.extend(
            project
                .metadata
                .fields
                .iter()
                .map(|field| custom_value(field, item).and_then(normalize)),
        );
    }
    values
}

fn mac_whitespace(character: char) -> bool {
    matches!(
        character,
        '\t' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

fn normalize(value: &str, case_sensitive: bool) -> Option<String> {
    (!value.is_empty()).then(|| {
        if case_sensitive {
            value.to_owned()
        } else {
            value.to_lowercase()
        }
    })
}

fn multivalue<'a>(values: impl Iterator<Item = &'a str>, case_sensitive: bool) -> Option<String> {
    let mut values: Vec<_> = values.filter(|value| !value.is_empty()).collect();
    values.sort_by(|left, right| {
        localized_case_insensitive(left, right).then_with(|| left.cmp(right))
    });
    normalize(&values.join("\u{1f}"), case_sensitive)
}

#[cfg(target_os = "macos")]
fn localized_case_insensitive(left: &str, right: &str) -> Ordering {
    use objc2_foundation::{NSComparisonResult, NSString};

    let left = NSString::from_str(left);
    let right = NSString::from_str(right);
    match left.localizedCaseInsensitiveCompare(&right) {
        NSComparisonResult::Ascending => Ordering::Less,
        NSComparisonResult::Same => Ordering::Equal,
        NSComparisonResult::Descending => Ordering::Greater,
    }
}

#[cfg(not(target_os = "macos"))]
fn localized_case_insensitive(left: &str, right: &str) -> Ordering {
    left.to_lowercase().cmp(&right.to_lowercase())
}

#[cfg(test)]
mod tests;
