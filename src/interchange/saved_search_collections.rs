use roxmltree::Node;

use crate::{
    organization::CollectionKind,
    project::Project,
    project_search::{SearchField, SearchMatch, SearchOptions},
};

pub(super) fn read(tree: Node<'_, '_>, project: &mut Project, warnings: &mut Vec<String>) {
    let Some(collections) = tree
        .children()
        .find(|node| node.has_tag_name("Collections"))
    else {
        return;
    };
    for (index, record) in collections
        .children()
        .filter(|node| node.has_tag_name("Collection"))
        .enumerate()
    {
        if record.attribute("Type") != Some("SavedSearch") {
            continue;
        }
        let title = super::text(record, "Title")
            .or_else(|| record.attribute("Title"))
            .filter(|title| !title.trim().is_empty());
        let result = title
            .ok_or_else(|| "missing collection title".to_owned())
            .and_then(|title| definition(record).map(|kind| (title, kind)));
        match result {
            Ok((title, kind)) => {
                let organization = project
                    .organization_state
                    .get_or_insert_with(Default::default);
                let id = organization.create_collection(title, kind);
                let _ = organization
                    .set_collection_view(id, super::corkboards::saved_search_view(record));
            }
            Err(reason) => {
                let name =
                    title.map_or_else(|| format!("#{}", index + 1), |title| format!("“{title}”"));
                warnings.push(format!("Skipped saved search {name}: {reason}."));
            }
        }
    }
}

fn definition(record: Node<'_, '_>) -> Result<CollectionKind, String> {
    let mut settings = record
        .children()
        .filter(|node| node.has_tag_name("SearchSettings"));
    let settings = match (settings.next(), settings.next()) {
        (Some(settings), None) => settings,
        (None, _) => return Err("missing SearchSettings".into()),
        _ => return Err("multiple SearchSettings elements".into()),
    };
    for attribute in settings.attributes() {
        if attribute.namespace().is_some()
            || !matches!(
                attribute.name(),
                "Operator" | "Type" | "CaseSensitive" | "IgnoreDiacritics" | "ExcludeTrash"
            )
        {
            return Err(format!("unsupported search setting {}", attribute.name()));
        }
    }
    if let Some(setting) = settings.children().find(Node::is_element) {
        return Err(format!(
            "unsupported search setting {}",
            setting.tag_name().name()
        ));
    }
    let query: String = settings
        .children()
        .filter(Node::is_text)
        .filter_map(|node| node.text())
        .collect();
    if query.trim().is_empty() {
        return Err("missing or blank query".into());
    }
    let mode = match settings.attribute("Operator") {
        Some("Any") => SearchMatch::AnyWord,
        Some("Exact") => SearchMatch::ExactPhrase,
        Some(value) => return Err(format!("unsupported Operator “{value}”")),
        None => return Err("missing Operator".into()),
    };
    let field = match settings.attribute("Type") {
        Some("All") => SearchField::All,
        Some("Title") => SearchField::Title,
        Some(value) => return Err(format!("unsupported Type “{value}”")),
        None => return Err("missing Type".into()),
    };
    let options = SearchOptions {
        field,
        mode,
        case_sensitive: flag(settings, "CaseSensitive", false)?,
        ignore_diacritics: flag(settings, "IgnoreDiacritics", false)?,
        exclude_trash: flag(settings, "ExcludeTrash", true)?,
        ..SearchOptions::default()
    };
    Ok(CollectionKind::search_with_options(query, options))
}

fn flag(settings: Node<'_, '_>, name: &str, optional: bool) -> Result<bool, String> {
    match settings.attribute(name) {
        Some("Yes") => Ok(true),
        Some("No") => Ok(false),
        None if optional => Ok(false),
        None => Err(format!("missing {name}")),
        Some(value) => Err(format!("invalid {name} “{value}”")),
    }
}
