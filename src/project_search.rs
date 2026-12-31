mod date_qualifiers;
mod duplicates;
mod replacement;
mod typed_metadata;
mod word_grammar;
pub use replacement::{ProjectReplacement, ReplaceField, ReplaceMode, ReplaceOptions};

use std::{borrow::Cow, ops::Range};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    project::{Item, Kind, Project},
    regex_search::{Bounds, Pattern},
    writing::{self, DocumentFindOptions, FindDirection},
};

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct SearchOptions {
    pub scope: SearchScope,
    pub field: SearchField,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub additional_fields: Vec<SearchField>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub custom_toggle_from_all: bool,
    pub mode: SearchMatch,
    pub order: SearchOrder,
    pub case_sensitive: bool,
    pub ignore_diacritics: bool,
    pub exclude_trash: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub exclude_templates: bool,
    #[serde(flatten, with = "compile_mode_serde")]
    pub compile_mode: SearchCompileMode,
    pub selected_only: bool,
    pub find_duplicates: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub invert_results: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct SearchFieldSelection {
    field: SearchField,
    additional_fields: Vec<SearchField>,
    custom_toggle_from_all: bool,
}

impl SearchOptions {
    /// Defaults for a new Project Search. Legacy criteria keep their serde defaults.
    pub fn factory() -> Self {
        Self {
            field: SearchField::All,
            mode: SearchMatch::AnyWord,
            ..Self::default()
        }
    }

    pub fn field_selection(&self) -> SearchFieldSelection {
        SearchFieldSelection {
            field: self.field,
            additional_fields: self.additional_fields.clone(),
            custom_toggle_from_all: self.custom_toggle_from_all,
        }
    }

    pub fn restore_field_selection(&mut self, selection: &SearchFieldSelection) {
        self.field = selection.field;
        self.additional_fields.clone_from(&selection.additional_fields);
        self.custom_toggle_from_all = selection.custom_toggle_from_all;
    }

    pub fn checked_fields(&self) -> impl Iterator<Item = SearchField> + '_ {
        std::iter::once(self.field).chain(
            self.additional_fields
                .iter()
                .copied()
                .filter(|field| self.field != SearchField::All && *field != SearchField::All),
        )
    }

    fn effective_field(&self) -> SearchField {
        if self.custom_toggle_from_all
            && self.checked_fields().all(|field| matches!(field, SearchField::Custom(_)))
        {
            SearchField::All
        } else {
            self.field
        }
    }

    pub fn fields(&self) -> impl Iterator<Item = SearchField> + '_ {
        let effective = self.effective_field();
        std::iter::once(effective).chain(
            self.additional_fields
                .iter()
                .copied()
                .filter(move |field| effective != SearchField::All && *field != SearchField::All),
        )
    }

    pub fn includes_text(&self) -> bool {
        self.fields().any(SearchField::includes_text)
    }

    pub fn select_field(&mut self, selected: SearchField, toggle: bool) {
        if !toggle || selected == SearchField::All || self.field == SearchField::All {
            self.custom_toggle_from_all =
                toggle && self.field == SearchField::All && matches!(selected, SearchField::Custom(_));
            self.field = selected;
            self.additional_fields.clear();
        } else if self.field == selected {
            self.field = if self.additional_fields.is_empty() {
                self.custom_toggle_from_all = false;
                SearchField::All
            } else {
                self.additional_fields.remove(0)
            };
        } else if let Some(index) = self
            .additional_fields
            .iter()
            .position(|field| *field == selected)
        {
            self.additional_fields.remove(index);
        } else {
            self.additional_fields.push(selected);
        }
    }

    pub fn remove_missing_custom_fields(&mut self, project: &Project) -> bool {
        let available = |field| match field {
            SearchField::Custom(id) => project.metadata.fields.iter().any(|field| field.id == id),
            _ => true,
        };
        let previous_count = self.additional_fields.len();
        self.additional_fields.retain(|field| available(*field));
        if available(self.field) {
            return self.additional_fields.len() != previous_count;
        }
        self.select_field(self.field, true);
        true
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchScope {
    #[default]
    Project,
    Draft,
    Research,
    Trash,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchCompileMode {
    Included,
    Excluded,
    #[default]
    #[serde(other)]
    Both,
}

mod compile_mode_serde {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::SearchCompileMode;

    #[derive(Serialize)]
    struct Current {
        compile_mode: SearchCompileMode,
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum StoredMode {
        Known(SearchCompileMode),
        Unknown(serde::de::IgnoredAny),
    }

    #[derive(Deserialize)]
    struct Stored {
        compile_mode: Option<StoredMode>,
        compile_only: Option<bool>,
    }

    pub(super) fn serialize<S: Serializer>(
        mode: &SearchCompileMode,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        Current {
            compile_mode: *mode,
        }
        .serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<SearchCompileMode, D::Error> {
        let stored = Stored::deserialize(deserializer)?;
        Ok(match stored.compile_mode {
            Some(StoredMode::Known(mode)) => mode,
            None if stored.compile_only == Some(true) => SearchCompileMode::Included,
            Some(StoredMode::Unknown(_)) | None => SearchCompileMode::Both,
        })
    }
}

impl SearchCompileMode {
    pub fn searches_included(self) -> bool {
        self != Self::Excluded
    }

    pub fn searches_excluded(self) -> bool {
        self != Self::Included
    }

    pub fn toggle_included(&mut self) {
        *self = match *self {
            Self::Excluded => Self::Both,
            Self::Both | Self::Included => Self::Excluded,
        };
    }

    pub fn toggle_excluded(&mut self) {
        *self = match *self {
            Self::Included => Self::Both,
            Self::Both | Self::Excluded => Self::Included,
        };
    }

    fn admits(self, item: &Item, direct: bool) -> bool {
        match self {
            Self::Both => true,
            Self::Included => {
                item.included
                    && (direct
                        || (matches!(item.kind, Kind::Folder | Kind::Text)
                            && !item.has_linked_media()
                            && item.replaceable_media_kind().is_none()))
            }
            Self::Excluded => !item.included,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchField {
    #[default]
    TitleAndText,
    TitleSynopsisAndText,
    TitleAndNotes,
    TextAndNotes,
    Title,
    Text,
    Synopsis,
    Notes,
    Label,
    Status,
    Keywords,
    SectionType,
    Custom(Uuid),
    All,
}

impl SearchField {
    pub fn includes_text(self) -> bool {
        matches!(
            self,
            Self::Text
                | Self::TextAndNotes
                | Self::TitleAndText
                | Self::TitleSynopsisAndText
                | Self::All
        )
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchMatch {
    #[default]
    Contains,
    WholeWords,
    ExactPhrase,
    AllWords,
    AnyWord,
    Exact,
    Regex,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchOrder {
    #[default]
    Binder,
    TitleAscending,
    TitleDescending,
    DateCreatedAscending,
    DateCreatedDescending,
}

pub fn search<'a>(project: &'a Project, query: &str, options: SearchOptions) -> Vec<&'a Item> {
    search_with_selection(project, query, options, &[])
}

pub fn search_with_selection<'a>(
    project: &'a Project,
    query: &str,
    options: SearchOptions,
    selection: &[Uuid],
) -> Vec<&'a Item> {
    search_results(project, query, options, selection)
        .into_iter()
        .map(|result| result.item)
        .collect()
}

pub struct SearchResult<'a> {
    pub item: &'a Item,
    /// Group background index for duplicate results in Binder Order.
    pub group: Option<usize>,
}

pub fn search_results<'a>(
    project: &'a Project,
    query: &str,
    mut options: SearchOptions,
    selection: &[Uuid],
) -> Vec<SearchResult<'a>> {
    options.remove_missing_custom_fields(project);
    let Some(matcher) = SearchQuery::new(query, options) else {
        return Vec::new();
    };
    search_results_for_query(project, &matcher, selection)
}

fn search_results_for_query<'a>(
    project: &'a Project,
    matcher: &SearchQuery<'_>,
    selection: &[Uuid],
) -> Vec<SearchResult<'a>> {
    let options = &matcher.options;
    let traversal = SearchTraversal {
        selection,
        excluded_templates: if options.exclude_templates {
            project.template_group()
        } else {
            None
        },
    };
    let mut results = Vec::new();
    for root in &project.items {
        let in_scope = options.selected_only
            || match options.scope {
                SearchScope::Project => true,
                SearchScope::Draft => root.kind == Kind::Draft,
                SearchScope::Research => root.kind == Kind::Research,
                SearchScope::Trash => root.kind == Kind::Trash,
            };
        if in_scope && !(options.exclude_trash && root.kind == Kind::Trash) {
            collect_matches(
                project,
                root,
                matcher,
                &traversal,
                false,
                true,
                &mut results,
            );
        }
    }
    let groups = if options.find_duplicates {
        duplicates::groups(project, &results, options)
    } else {
        vec![None; results.len()]
    };
    let mut results: Vec<_> = results
        .into_iter()
        .zip(groups)
        .filter(|(_, group)| !options.find_duplicates || group.is_some())
        .map(|(item, group)| SearchResult { item, group })
        .collect();
    arrange_search_results(&mut results, options.order);
    if options.order != SearchOrder::Binder {
        for result in &mut results {
            result.group = None;
        }
    }
    results
}

/// Sort precomputed hits while retaining their duplicate group assignments.
/// For explicit sort ties, supply hits in Binder order to preserve that order.
pub fn arrange_search_results(results: &mut [SearchResult<'_>], order: SearchOrder) {
    let created = |result: &SearchResult<'_>| {
        result
            .item
            .created_at
            .as_ref()
            .and_then(crate::project::ItemTimestamp::unix_timestamp_nanos)
    };
    match order {
        SearchOrder::Binder => results.sort_by_key(|result| result.group),
        SearchOrder::TitleAscending => {
            results.sort_by_cached_key(|result| result.item.title.to_lowercase());
        }
        SearchOrder::TitleDescending => {
            results
                .sort_by_cached_key(|result| std::cmp::Reverse(result.item.title.to_lowercase()));
        }
        SearchOrder::DateCreatedAscending => {
            results.sort_by_cached_key(created);
        }
        SearchOrder::DateCreatedDescending => {
            results.sort_by_cached_key(|result| std::cmp::Reverse(created(result)));
        }
    }
}

struct SearchTraversal<'a> {
    selection: &'a [Uuid],
    excluded_templates: Option<Uuid>,
}

fn collect_matches<'a>(
    project: &'a Project,
    item: &'a Item,
    query: &SearchQuery<'_>,
    traversal: &SearchTraversal<'_>,
    ancestor_selected: bool,
    top_level: bool,
    results: &mut Vec<&'a Item>,
) {
    if traversal.excluded_templates == Some(item.id) {
        return;
    }
    let direct = if query.options.selected_only {
        traversal.selection.contains(&item.id)
    } else {
        top_level && query.options.scope == SearchScope::Project
    };
    let in_scope = !query.options.selected_only || direct || ancestor_selected;
    if in_scope
        && !matches!(item.kind, Kind::Draft | Kind::Trash)
        && (!top_level || direct)
        && query.options.compile_mode.admits(item, direct)
        && query.matches(item, Some(project))
    {
        results.push(item);
    }
    for child in &item.children {
        collect_matches(project, child, query, traversal, in_scope, false, results);
    }
}

enum SearchMatcher<'a> {
    DateOnly,
    Literal(&'a str),
    Words(word_grammar::WordQuery),
    Any,
    Regex(Pattern),
}

struct SearchQuery<'a> {
    matcher: SearchMatcher<'a>,
    date: Option<date_qualifiers::DateMatch>,
    custom_date: Option<typed_metadata::CustomDateMatch>,
    options: SearchOptions,
}

impl<'a> SearchQuery<'a> {
    fn new(query: &'a str, options: SearchOptions) -> Option<Self> {
        let (text, date) = date_qualifiers::split(query)
            .map_or((query, None), |(text, date)| (text, Some(date.prepare())));
        Self::with_date(text, date, options)
    }

    fn with_date(
        text: &'a str,
        date: Option<date_qualifiers::DateMatch>,
        options: SearchOptions,
    ) -> Option<Self> {
        let custom_date = (date.is_none()
            && options
                .fields()
                .any(|field| matches!(field, SearchField::Custom(_))))
        .then(|| typed_metadata::CustomDateMatch::parse(text))
        .flatten();
        let matcher = match (options.mode, text) {
            (_, "") if date.is_some() => SearchMatcher::DateOnly,
            (_, "") => return None,
            (_, "*") => SearchMatcher::Any,
            (SearchMatch::AnyWord | SearchMatch::AllWords, text) => {
                SearchMatcher::Words(word_grammar::WordQuery::parse(text, &options))
            }
            (SearchMatch::Regex, pattern) => {
                SearchMatcher::Regex(Pattern::new(pattern, options.case_sensitive)?)
            }
            (_, literal) => SearchMatcher::Literal(literal.trim()),
        };
        Some(Self {
            matcher,
            date,
            custom_date,
            options,
        })
    }

    fn matches(&self, item: &Item, project: Option<&Project>) -> bool {
        let matched = self.date.as_ref().is_none_or(|date| date.matches(item))
            && self.matches_text(item, project);
        matched ^ self.options.invert_results
    }

    fn matches_text(&self, item: &Item, project: Option<&Project>) -> bool {
        if matches!(self.matcher, SearchMatcher::DateOnly) {
            return true;
        }
        let field = self.options.effective_field();
        if field == SearchField::All && matches!(self.matcher, SearchMatcher::Any) {
            return true;
        }
        if field == SearchField::Keywords
            && self.options.additional_fields.is_empty()
            && matches!(self.matcher, SearchMatcher::Any)
        {
            return project.is_some_and(|project| keywords(project, item).next().is_some());
        }
        let includes_text = self.options.includes_text();
        let manuscript = includes_text.then(|| manuscript_text(item));
        let text = manuscript
            .as_deref()
            .filter(|text| item.kind == Kind::Text || !text.is_empty());
        let label = project.map_or(item.label.as_deref(), |project| {
            project.metadata.label_name(item)
        });
        let status = project.map_or(item.status.as_deref(), |project| {
            project.metadata.status_name(item)
        });
        let fields = || {
            self.options.fields().flat_map(|field| {
                item_fields(item, text, field, label, status)
                    .into_iter()
                    .flatten()
            })
        };
        let metadata = searchable_metadata(project, item, &self.options);
        let custom_fields: Vec<_> = project
            .into_iter()
            .flat_map(|project| &project.metadata.fields)
            .filter(|definition| {
                field == SearchField::All
                    || self
                        .options
                        .fields()
                        .any(|field| field == SearchField::Custom(definition.id))
            })
            .collect();
        let date_only = self.custom_date.is_some()
            && self.options.fields().all(|selected| {
                custom_fields.iter().any(|field| {
                    selected == SearchField::Custom(field.id)
                        && field.kind == crate::metadata::FieldKind::Date
                })
            });
        let date_matched = self
            .custom_date
            .as_ref()
            .is_some_and(|date| custom_fields.iter().any(|field| date.matches(field, item)));
        let custom = if matches!(self.matcher, SearchMatcher::Any) {
            Vec::new()
        } else {
            custom_fields
                .iter()
                .flat_map(|field| typed_metadata::values(field, item, self.options.case_sensitive))
                .collect()
        };
        let ordinary = || fields().chain(metadata.iter().copied());
        let custom = || custom.iter().map(Cow::as_ref);
        let values = || ordinary().chain(custom());
        let mut annotations = item
            .rich_text
            .iter()
            .flat_map(|rich| rich.annotations())
            .filter(|annotation| includes_text && !annotation.kind.is_inline());
        match &self.matcher {
            SearchMatcher::DateOnly => true,
            SearchMatcher::Literal(query)
                if field == SearchField::TitleAndText
                    && self.options.additional_fields.is_empty()
                    && self.options.mode == SearchMatch::Contains
                    && !self.options.case_sensitive
                    && !self.options.ignore_diacritics =>
            {
                writing::project_query_matches(query, &item.title, text.unwrap_or_default())
            }
            SearchMatcher::Literal(query) => {
                date_matched || (!date_only && matches_fields(values(), query, &self.options))
            }
            SearchMatcher::Words(query) => {
                query.matches_with_calendar(values(), date_matched, date_only)
            }
            SearchMatcher::Any => {
                ordinary().any(|value| !value.is_empty())
                    || (self
                        .options
                        .fields()
                        .any(|field| field == SearchField::Text)
                        && text.is_some())
                    || annotations.any(|annotation| !annotation.body.is_empty())
                    || custom_fields
                        .iter()
                        .any(|field| typed_metadata::populated(field, item))
            }
            SearchMatcher::Regex(pattern) => {
                let find = |text: &str| {
                    !pattern
                        .matches(text, 0..text.len(), Bounds::Scoped, "")
                        .is_empty()
                };
                date_matched
                    || (!date_only
                        && (values().any(find)
                            || annotations.any(|annotation| find(&annotation.body))))
            }
        }
    }
}

pub fn matches(item: &Item, query: &str, options: SearchOptions) -> bool {
    SearchQuery::new(query, options).is_some_and(|query| query.matches(item, None))
}

pub fn matches_in_project(
    project: &Project,
    item: &Item,
    query: &str,
    options: SearchOptions,
) -> bool {
    SearchQuery::new(query, options).is_some_and(|query| query.matches(item, Some(project)))
}

/// Returns the ordinary text portion of a Project Search query.
pub fn ordinary_query(query: &str) -> &str {
    date_qualifiers::split(query).map_or(query, |(text, _)| text)
}

/// Finds the Project Search terms that have visible ranges in manuscript text.
pub fn manuscript_highlight_ranges(
    text: &str,
    query: &str,
    options: &SearchOptions,
) -> Vec<Range<usize>> {
    if !options.includes_text() || options.invert_results || options.find_duplicates {
        return Vec::new();
    }
    let query = ordinary_query(query).trim();
    if query.is_empty() || query == "*" {
        return Vec::new();
    }
    let literal_ranges = |term: &str, whole_word| {
        if options.ignore_diacritics && cfg!(target_os = "macos") {
            crate::word_edge_search::diacritic_insensitive_ranges(
                text, term, 0..text.len(), options.case_sensitive, whole_word,
            )
        } else {
            writing::document_matches(
                text, term, 0..text.len(),
                DocumentFindOptions { case_sensitive: options.case_sensitive, whole_word },
            ).unwrap_or_default()
        }
    };
    let mut ranges = match options.mode {
        SearchMatch::Contains | SearchMatch::ExactPhrase | SearchMatch::WholeWords =>
            literal_ranges(query, options.mode == SearchMatch::WholeWords),
        SearchMatch::AnyWord | SearchMatch::AllWords =>
            word_grammar::WordQuery::parse(query, options)
                .positive_terms()
                .flat_map(|term| literal_ranges(term, false))
                .collect(),
        SearchMatch::Regex => Pattern::new(query, options.case_sensitive)
            .map(|pattern| {
                pattern.matches(text, 0..text.len(), Bounds::Scoped, "")
                    .into_iter().map(|matched| matched.range).collect()
            }).unwrap_or_default(),
        SearchMatch::Exact => {
            let body = text.trim();
            let folded_body = word_grammar::fold_diacritics(body, options.ignore_diacritics);
            let folded_query = word_grammar::fold_diacritics(query, options.ignore_diacritics);
            if !exact_match(&folded_body, &folded_query, options.case_sensitive) {
                return Vec::new();
            }
            let start = text.len() - text.trim_start().len();
            vec![start..start + body.len()]
        }
    };
    ranges.retain(|range| !range.is_empty());
    ranges.sort_unstable_by_key(|range| (range.start, range.end));
    let mut combined: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        if let Some(previous) = combined.last_mut()
            && range.start <= previous.end
        {
            previous.end = previous.end.max(range.end);
        } else {
            combined.push(range);
        }
    }
    combined
}

/// Finds a qualifying Project Search match in the selectable body text.
pub fn literal_body_match(
    item: &Item,
    query: &str,
    options: &SearchOptions,
) -> Option<Range<usize>> {
    let query = query.trim();
    if !options.includes_text() || query.is_empty() {
        return None;
    }
    match options.mode {
        SearchMatch::Contains | SearchMatch::ExactPhrase | SearchMatch::WholeWords => {
            literal_match_range(
                &item.text,
                query,
                options.case_sensitive,
                options.mode == SearchMatch::WholeWords,
            )
        }
        SearchMatch::Exact => {
            let body = item.text.trim();
            let manuscript = manuscript_text(item);
            if !exact_match(body, query, options.case_sensitive)
                || !exact_match(manuscript.trim(), query, options.case_sensitive)
            {
                return None;
            }
            let start = item.text.len() - item.text.trim_start().len();
            Some(start..start + body.len())
        }
        SearchMatch::AllWords | SearchMatch::AnyWord | SearchMatch::Regex => None,
    }
}

fn literal_match_range(
    text: &str,
    query: &str,
    case_sensitive: bool,
    whole_word: bool,
) -> Option<Range<usize>> {
    writing::document_find(
        text,
        query,
        None,
        FindDirection::Forward,
        None,
        DocumentFindOptions {
            case_sensitive,
            whole_word,
        },
    )
}

fn exact_match(field: &str, query: &str, case_sensitive: bool) -> bool {
    if case_sensitive {
        field == query
    } else {
        field.to_lowercase() == query.to_lowercase()
    }
}

fn manuscript_text(item: &Item) -> Cow<'_, str> {
    let Some(rich) = &item.rich_text else {
        return Cow::Borrowed(&item.text);
    };
    let mut tables: Vec<_> = rich
        .tables()
        .iter()
        .filter(|table| table.rows().iter().flatten().any(|cell| !cell.is_empty()))
        .map(|table| {
            let anchor = table
                .anchor()
                .filter(|&anchor| item.text.is_char_boundary(anchor))
                .unwrap_or(item.text.len());
            (anchor, table)
        })
        .collect();
    if tables.is_empty() {
        return Cow::Borrowed(&item.text);
    }
    tables.sort_by_key(|&(anchor, _)| anchor);

    let mut text = String::new();
    let append_block = |text: &mut String, block: &str| {
        if !text.is_empty()
            && !block.is_empty()
            && !text.ends_with('\n')
            && !block.starts_with('\n')
        {
            text.push('\n');
        }
        text.push_str(block);
    };
    let mut start = 0;
    for (anchor, table) in tables {
        append_block(&mut text, &item.text[start..anchor]);
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        let cells = table.rows().iter().enumerate().flat_map(|(row, cells)| {
            cells.iter().enumerate().filter_map(move |(column, cell)| {
                (table.horizontal_merge_width(row, column) > 0).then_some(cell.as_str())
            })
        });
        for (index, cell) in cells.enumerate() {
            if index > 0 {
                text.push('\n');
            }
            text.push_str(cell);
        }
        start = anchor;
    }
    append_block(&mut text, &item.text[start..]);
    Cow::Owned(text)
}

fn item_fields<'a>(
    item: &'a Item,
    text: Option<&'a str>,
    field: SearchField,
    label: Option<&'a str>,
    status: Option<&'a str>,
) -> [Option<&'a str>; 6] {
    let title = Some(item.title.as_str());
    let notes = item.notes.as_deref();
    let synopsis = item.synopsis.as_deref();
    match field {
        SearchField::All => [title, text, synopsis, notes, label, status],
        SearchField::TitleAndText => [title, text, None, None, None, None],
        SearchField::TitleSynopsisAndText => [title, text, synopsis, None, None, None],
        SearchField::TitleAndNotes => [title, None, None, notes, None, None],
        SearchField::TextAndNotes => [None, text, None, notes, None, None],
        SearchField::Title => [title, None, None, None, None, None],
        SearchField::Text => [None, text, None, None, None, None],
        SearchField::Synopsis => [None, None, synopsis, None, None, None],
        SearchField::Notes => [None, None, None, notes, None, None],
        SearchField::Label => [None, None, None, None, label, None],
        SearchField::Status => [None, None, None, None, None, status],
        SearchField::Keywords | SearchField::SectionType | SearchField::Custom(_) => [None; 6],
    }
}

fn keywords<'a>(project: &'a Project, item: &Item) -> impl Iterator<Item = &'a str> {
    let id = item.id;
    project
        .organization_state
        .iter()
        .flat_map(move |organization| organization.item_keywords(id))
        .map(|keyword| keyword.name.as_str())
}

fn custom_value<'a>(
    field: &'a crate::metadata::FieldDefinition,
    item: &'a Item,
) -> Option<&'a str> {
    use crate::metadata::{FieldValue, choice_name};

    match item.metadata.custom.get(&field.id)? {
        FieldValue::Text(value) | FieldValue::Date(value) => Some(value),
        FieldValue::Checkbox(true) => Some("Yes"),
        FieldValue::Checkbox(false) => Some("No"),
        FieldValue::List(id) => choice_name(&field.options, Some(*id)),
    }
}

fn searchable_metadata<'a>(
    project: Option<&'a Project>,
    item: &'a Item,
    options: &SearchOptions,
) -> Vec<&'a str> {
    let Some(project) = project else {
        return Vec::new();
    };
    let all = options.effective_field() == SearchField::All;
    let section = if all {
        crate::metadata::choice_name(&project.metadata.sections, item.metadata.section)
    } else if options.fields().any(|field| field == SearchField::SectionType) {
        project.section_name(item.id)
    } else {
        None
    };
    let include_keywords = all || options.fields().any(|field| field == SearchField::Keywords);
    keywords(project, item)
        .filter(|_| include_keywords)
        .chain(section)
        .chain(
            all.then_some(item.metadata.story_category.trim())
                .filter(|name| !name.is_empty()),
        )
        .chain(
            item.metadata
                .story_type
                .filter(|_| all)
                .map(|kind| kind.name()),
        )
        .collect()
}

fn matches_fields<'a>(
    mut fields: impl Iterator<Item = &'a str>,
    query: &str,
    options: &SearchOptions,
) -> bool {
    if query.is_empty() {
        return false;
    }
    let query = word_grammar::fold_diacritics(query, options.ignore_diacritics);
    fields.any(|field| {
        let field = word_grammar::fold_diacritics(field, options.ignore_diacritics);
        match options.mode {
            SearchMatch::Contains | SearchMatch::ExactPhrase | SearchMatch::WholeWords => {
                literal_match_range(
                    &field,
                    &query,
                    options.case_sensitive,
                    options.mode == SearchMatch::WholeWords,
                )
                .is_some()
            }
            SearchMatch::Exact => exact_match(field.trim(), &query, options.case_sensitive),
            SearchMatch::AllWords | SearchMatch::AnyWord | SearchMatch::Regex => {
                unreachable!("word and regex searches use prepared matchers")
            }
        }
    })
}

/// Returns the root-to-parent path. A root has an empty path.
pub fn ancestor_path(project: &Project, id: Uuid) -> Option<Vec<Uuid>> {
    fn find(items: &[Item], id: Uuid, path: &mut Vec<Uuid>) -> bool {
        for item in items {
            if item.id == id {
                return true;
            }
            if !item.children.is_empty() {
                path.push(item.id);
                if find(&item.children, id, path) {
                    return true;
                }
                path.pop();
            }
        }
        false
    }
    let mut path = Vec::new();
    find(&project.items, id, &mut path).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binder_story_metadata_survives_serialization_and_is_searchable() {
        let mut project = Project::new("Fixture");
        let mut item = Item::new("Harbor", Kind::Text);
        item.metadata.story_type = Some(crate::metadata::StoryType::Place);
        item.metadata.story_category = "Trade Routes".into();
        let id = item.id;
        let saved = serde_json::to_string(&item).unwrap();
        project.items[0]
            .children
            .push(serde_json::from_str(&saved).unwrap());
        let organization = project
            .organization_state
            .get_or_insert_with(Default::default);
        let tag = organization.create_keyword("Smuggling");
        organization.assign_keyword(id, tag).unwrap();

        for query in ["Place", "Trade Routes", "Smuggling"] {
            let results = search(&project, query, SearchOptions::factory());
            assert_eq!(
                results.iter().map(|item| item.id).collect::<Vec<_>>(),
                [id],
                "query: {query}",
            );
        }
    }

    #[cfg(target_os = "macos")]
    mod regular_expressions {
        use super::*;
        use crate::rich_text::{AnnotationKind, RichText};

        const OPTIONS: SearchOptions = SearchOptions {
            scope: SearchScope::Project,
            field: SearchField::Text,
            additional_fields: Vec::new(),
            custom_toggle_from_all: false,
            mode: SearchMatch::Regex,
            order: SearchOrder::Binder,
            case_sensitive: false,
            ignore_diacritics: false,
            exclude_trash: false,
            exclude_templates: false,
            compile_mode: SearchCompileMode::Both,
            selected_only: false,
            find_duplicates: false,
            invert_results: false,
        };
        const TOKENS: [&str; 4] = [
            "Zed Witness",
            "Alpha Witness",
            "Outside Draft",
            "Discarded Witness",
        ];

        fn fixture() -> Project {
            let mut project = Project::new("Fixture");
            let mut branch = Item::new("Chapter", Kind::Folder);
            branch.expanded = false;
            let mut zed = Item::new(TOKENS[0], Kind::Text);
            zed.text = "prefix Féra-12 suffix\nonlyZ second".into();
            branch.children.push(zed);
            let mut alpha = Item::new(TOKENS[1], Kind::Text);
            alpha.text = "prefix FEra-28 suffix".into();
            alpha.included = false;
            project.items[0].children = vec![branch, alpha];
            for (index, text) in ["prefix Féra-36 suffix", "prefix Féra-47 suffix"]
                .into_iter()
                .enumerate()
            {
                let mut item = Item::new(TOKENS[index + 2], Kind::Text);
                item.text = text.into();
                project.items[index + 1].children.push(item);
            }
            let mut notes = Item::new("Mid Notes", Kind::Text);
            notes.text = "unrelated".into();
            notes.notes = Some("NOTENEBULA15".into());
            notes.synopsis = Some("SYNNEBULA25".into());
            let mut rich = RichText::default();
            rich.add_annotation(
                &notes.text,
                0..1,
                AnnotationKind::Comment,
                "COMMENTNEBULA35",
            )
            .unwrap();
            rich.add_annotation(&notes.text, 1..2, AnnotationKind::Footnote, "FOOTNEBULA45")
                .unwrap();
            notes.rich_text = Some(rich);
            project.items[2].children.push(notes);
            project
        }

        fn titles(project: &Project, query: &str, options: SearchOptions) -> Vec<String> {
            search(project, query, options.clone())
                .into_iter()
                .map(|item| item.title.clone())
                .collect()
        }

        #[test]
        fn searches_unicode_lines_case_and_zero_width() {
            let project = fixture();
            for (pattern, expected) in [
                (r"f\p{L}+-\d+", TOKENS.as_slice()),
                (r"^f.ra-[0-9]+$", &[]),
                (r"^onlyZ second$", &TOKENS[..1]),
                (r"suffix.onlyZ", &[]),
                (r"(?s)suffix.onlyZ", &TOKENS[..1]),
                (r"(?=Féra)", &[TOKENS[0], TOKENS[2], TOKENS[3]]),
                ("(", &[]),
                ("", &[]),
            ] {
                assert_eq!(titles(&project, pattern, OPTIONS), expected, "{pattern}");
            }
            assert_eq!(
                titles(&project, "*", OPTIONS),
                [TOKENS[0], TOKENS[1], TOKENS[2], TOKENS[3], "Mid Notes"]
            );
            let sensitive = SearchOptions {
                case_sensitive: true,
                ..OPTIONS
            };
            assert!(titles(&project, r"f.ra-[0-9]+", sensitive.clone()).is_empty());
            assert_eq!(titles(&project, r"F.ra-[0-9]+", sensitive.clone()), TOKENS);
            for ignore_diacritics in [false, true] {
                assert_eq!(
                    titles(
                        &project,
                        r"fera-\d+",
                        SearchOptions {
                            ignore_diacritics,
                            ..OPTIONS
                        }
                    ),
                    [TOKENS[1]]
                );
            }
        }

        #[test]
        fn searches_independent_fields_and_linked_annotations() {
            let project = fixture();
            for (pattern, field, expected) in [
                ("^Alpha Witness$", SearchField::Title, &[TOKENS[1]][..]),
                ("F.ra-28", SearchField::Title, &[]),
                ("^NOTENEBULA15$", SearchField::Notes, &["Mid Notes"]),
                ("^NOTENEBULA15$", SearchField::Text, &[]),
                ("^SYNNEBULA25$", SearchField::Synopsis, &["Mid Notes"]),
                ("^SYNNEBULA25$", SearchField::Text, &[]),
                ("^COMMENTNEBULA35$", SearchField::Text, &["Mid Notes"]),
                ("^COMMENTNEBULA35$", SearchField::Notes, &[]),
                ("^FOOTNEBULA45$", SearchField::Text, &["Mid Notes"]),
                ("NEBULA[0-9]+", SearchField::All, &["Mid Notes"]),
                ("^$", SearchField::Notes, &[]),
            ] {
                assert_eq!(
                    titles(&project, pattern, SearchOptions { field, ..OPTIONS }),
                    expected,
                    "{pattern} in {field:?}"
                );
            }
        }

        #[test]
        fn combines_tree_scope_compile_and_selection_restrictions() {
            let project = fixture();
            let pattern = r"f.ra-[0-9]+";
            let draft = SearchOptions {
                scope: SearchScope::Draft,
                ..OPTIONS
            };
            assert_eq!(titles(&project, pattern, draft.clone()), TOKENS[..2]);
            assert_eq!(
                titles(
                    &project,
                    pattern,
                    SearchOptions {
                        compile_mode: SearchCompileMode::Included,
                        ..draft.clone()
                    }
                ),
                TOKENS[..1]
            );
            assert_eq!(
                titles(
                    &project,
                    pattern,
                    SearchOptions {
                        exclude_trash: true,
                        ..OPTIONS
                    }
                ),
                TOKENS[..3]
            );
            let folder = &project.items[0].children[0];
            let selected = search_with_selection(
                &project,
                pattern,
                SearchOptions {
                    selected_only: true,
                    ..OPTIONS
                },
                &[folder.id],
            );
            assert_eq!(selected.len(), 1);
            assert_eq!(selected[0].id, folder.children[0].id);
            assert_eq!(
                ancestor_path(&project, selected[0].id),
                Some(vec![project.items[0].id, folder.id])
            );
        }
    }

    #[test]
    fn loads_older_search_options_with_unrestricted_defaults() {
        let options: SearchOptions =
            serde_json::from_str(r#"{"mode":"whole_words","scope":"draft"}"#).unwrap();
        assert_eq!(
            options,
            SearchOptions {
                mode: SearchMatch::WholeWords,
                scope: SearchScope::Draft,
                ..Default::default()
            }
        );
    }

    #[test]
    fn find_project_text_and_return_an_empty_result() {
        let mut project = Project::new("Fixture");
        let id = project.items[0].children[0].id;
        project.get_mut(id).unwrap().text = "Alpha beta.".into();
        assert_eq!(
            search(&project, "Alpha", SearchOptions::default())[0].id,
            id
        );
        assert!(search(&project, "absent", SearchOptions::default()).is_empty());
        assert!(search(&project, "", SearchOptions::default()).is_empty());
    }

    #[test]
    fn reveal_returns_collapsed_ancestors_in_tree_order() {
        let mut project = Project::new("Fixture");
        let draft = &mut project.items[0];
        draft.expanded = false;
        let mut folder = Item::new("Act", Kind::Folder);
        folder.expanded = false;
        let child = Item::new("Needle", Kind::Text);
        let id = child.id;
        let expected = vec![draft.id, folder.id];
        folder.children.push(child);
        draft.children.push(folder);
        assert_eq!(
            search(&project, "Needle", SearchOptions::default())[0].id,
            id
        );
        assert_eq!(ancestor_path(&project, id), Some(expected));
        assert_eq!(ancestor_path(&project, Uuid::new_v4()), None);
    }

    #[test]
    fn scope_fields_matching_and_order_are_independent() {
        let mut project = Project::new("Fixture");
        for title in ["Zebra", "alpha"] {
            let mut item = Item::new(title, Kind::Text);
            item.notes = Some("A zebra sleeps.".into());
            project.items[1].children.push(item);
        }
        let options = SearchOptions {
            scope: SearchScope::Research,
            field: SearchField::Notes,
            mode: SearchMatch::AllWords,
            order: SearchOrder::TitleAscending,
            ..SearchOptions::default()
        };
        let results = search(&project, "ZEBRA sleeps", options.clone());
        assert_eq!(
            results
                .iter()
                .map(|item| item.title.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "Zebra"]
        );
        assert_eq!(search(&project, "zeb sleeps", options.clone()).len(), 2);
        assert!(
            search(
                &project,
                "ZEBRA sleeps",
                SearchOptions {
                    case_sensitive: true,
                    ..options.clone()
                }
            )
            .is_empty()
        );
        assert!(
            search(
                &project,
                "zebra",
                SearchOptions {
                    scope: SearchScope::Draft,
                    ..options.clone()
                }
            )
            .is_empty()
        );
    }
}

#[cfg(test)]
mod table_text_tests;

#[cfg(test)]
mod compile_filter_tests;
