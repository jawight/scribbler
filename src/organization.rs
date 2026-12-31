use crate::{group_views::GroupViewMode, project_search::SearchOptions};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::net::Ipv6Addr;
use uuid::Uuid;

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Organization {
    collections: Vec<Collection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_saved_search: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sidebar_collection_position: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_results: Option<(String, SearchOptions)>,
    keywords: Vec<Keyword>,
    assignments: BTreeMap<Uuid, Vec<Uuid>>,
    bookmarks: Vec<Bookmark>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_bookmark_folder: Option<Uuid>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub skip_project_bookmark_folder_prompt: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    pub id: Uuid,
    pub name: String,
    pub kind: CollectionKind,
    #[serde(default, skip_serializing_if = "CollectionView::is_default")]
    pub view: CollectionView,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked_group_view: Option<GroupViewMode>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CollectionView {
    pub outline: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub scrivenings: bool,
    pub arrangement: CardArrangement,
}

impl CollectionView {
    pub fn mode(self) -> GroupViewMode {
        if self.scrivenings {
            GroupViewMode::Scrivenings
        } else if self.outline {
            GroupViewMode::Outline
        } else {
            GroupViewMode::Corkboard
        }
    }

    pub fn set_mode(&mut self, mode: GroupViewMode) {
        self.outline = mode == GroupViewMode::Outline;
        self.scrivenings = mode == GroupViewMode::Scrivenings;
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardArrangement {
    #[default]
    Linear,
    LabelLanes,
    Freeform,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CollectionKind {
    Standard {
        items: Vec<Uuid>,
    },
    Search {
        #[serde(default)]
        query: String,
        #[serde(default)]
        options: SearchOptions,
    },
}

impl CollectionKind {
    pub fn standard() -> Self {
        Self::Standard { items: Vec::new() }
    }

    pub fn search(query: impl Into<String>) -> Self {
        Self::search_with_options(query, SearchOptions::default())
    }

    pub fn search_with_options(query: impl Into<String>, options: SearchOptions) -> Self {
        Self::Search {
            query: query.into(),
            options,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Keyword {
    pub id: Uuid,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
}

impl Keyword {
    pub fn display_color(&self) -> [u8; 3] {
        self.color.unwrap_or([76, 129, 187])
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    pub id: Uuid,
    pub owner: Option<Uuid>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub title_formatting: Vec<crate::rich_text::FormatSpan>,
    pub target: ReferenceTarget,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum ReferenceTarget {
    Item(Uuid),
    External(String),
}

impl ReferenceTarget {
    pub fn validate(&self) -> Result<(), OrganizationError> {
        match self {
            Self::Item(_) => Ok(()),
            Self::External(address) if valid_web_address(address) => Ok(()),
            Self::External(_) => Err(OrganizationError::InvalidExternalLink),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrganizationError {
    MissingCollection,
    MissingReference,
    MissingKeyword,
    WrongCollectionKind,
    InvalidPosition,
    InvalidExternalLink,
}

impl fmt::Display for OrganizationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::MissingCollection => "The collection no longer exists.",
            Self::MissingReference => "The reference no longer exists.",
            Self::MissingKeyword => "The keyword no longer exists.",
            Self::WrongCollectionKind => "This operation is unavailable for this collection type.",
            Self::InvalidPosition => "The reference position is outside the list.",
            Self::InvalidExternalLink => "Enter an absolute HTTP or HTTPS link with a valid host.",
        })
    }
}

impl std::error::Error for OrganizationError {}

impl Organization {
    pub fn collections(&self) -> &[Collection] {
        &self.collections
    }

    pub fn collection(&self, id: Uuid) -> Option<&Collection> {
        self.collections
            .iter()
            .find(|collection| collection.id == id)
    }

    pub fn create_collection(&mut self, name: impl Into<String>, kind: CollectionKind) -> Uuid {
        let id = Uuid::new_v4();
        self.insert_collection(id, name, kind);
        id
    }

    pub(crate) fn insert_collection(
        &mut self,
        id: Uuid,
        name: impl Into<String>,
        mut kind: CollectionKind,
    ) {
        if let CollectionKind::Standard { items } = &mut kind {
            let mut seen = HashSet::new();
            items.retain(|id| seen.insert(*id));
        }
        self.collections.push(Collection {
            id,
            name: name.into(),
            kind,
            view: CollectionView::default(),
            locked_group_view: None,
        });
    }

    pub(crate) fn set_standard_collection(&mut self, name: &str, items: Vec<Uuid>) -> Uuid {
        if let Some(collection) = self.collections.iter_mut().find(|collection| {
            collection.name == name && matches!(collection.kind, CollectionKind::Standard { .. })
        }) {
            collection.kind = CollectionKind::Standard { items };
            collection.id
        } else {
            self.create_collection(name, CollectionKind::Standard { items })
        }
    }

    pub fn replace_standard_collection_items(
        &mut self,
        id: Uuid,
        mut items: Vec<Uuid>,
    ) -> Result<(), OrganizationError> {
        let mut seen = HashSet::new();
        items.retain(|id| seen.insert(*id));
        *self.standard_items_mut(id)? = items;
        Ok(())
    }

    pub fn freeze_saved_search(
        &mut self,
        id: Uuid,
        mut items: Vec<Uuid>,
    ) -> Result<(), OrganizationError> {
        let collection = self.collection_mut(id)?;
        if !matches!(collection.kind, CollectionKind::Search { .. }) {
            return Err(OrganizationError::WrongCollectionKind);
        }
        let mut seen = HashSet::new();
        items.retain(|id| seen.insert(*id));
        collection.kind = CollectionKind::Standard { items };
        if self.active_saved_search == Some(id) {
            self.active_saved_search = None;
        }
        Ok(())
    }

    pub fn set_collection_view(
        &mut self,
        id: Uuid,
        mut view: CollectionView,
    ) -> Result<bool, OrganizationError> {
        let collection = self.collection_mut(id)?;
        if matches!(collection.kind, CollectionKind::Search { .. })
            && view.arrangement == CardArrangement::Freeform
        {
            view.arrangement = CardArrangement::Linear;
        }
        Ok(std::mem::replace(&mut collection.view, view) != view)
    }

    pub fn set_collection_view_lock(
        &mut self,
        id: Uuid,
        mode: Option<GroupViewMode>,
    ) -> Result<bool, OrganizationError> {
        let collection = self.collection_mut(id)?;
        Ok(std::mem::replace(&mut collection.locked_group_view, mode) != mode)
    }

    pub(crate) fn reorder_collection(
        &mut self,
        id: Uuid,
        order: Vec<Uuid>,
    ) -> Result<bool, OrganizationError> {
        let items = self.standard_items_mut(id)?;
        if items.len() != order.len()
            || items.iter().collect::<HashSet<_>>() != order.iter().collect()
        {
            return Err(OrganizationError::WrongCollectionKind);
        }
        if *items == order {
            return Ok(false);
        }
        *items = order;
        Ok(true)
    }

    pub fn rename_collection(
        &mut self,
        id: Uuid,
        name: impl Into<String>,
    ) -> Result<(), OrganizationError> {
        self.collection_mut(id)?.name = name.into();
        Ok(())
    }

    pub fn remove_collection(&mut self, id: Uuid) -> bool {
        let len = self.collections.len();
        self.collections.retain(|collection| collection.id != id);
        if self.active_saved_search == Some(id) {
            self.active_saved_search = None;
        }
        self.collections.len() != len
    }

    pub fn add_collection_item(
        &mut self,
        collection: Uuid,
        item: Uuid,
    ) -> Result<bool, OrganizationError> {
        let items = self.standard_items_mut(collection)?;
        if items.contains(&item) {
            return Ok(false);
        }
        items.push(item);
        Ok(true)
    }

    pub fn insert_collection_copies(
        &mut self,
        collection: Uuid,
        anchor: Uuid,
        copies: &[Uuid],
    ) -> Result<(), OrganizationError> {
        let items = self.standard_items_mut(collection)?;
        let index = items.iter().position(|id| *id == anchor)
            .map_or(items.len(), |index| index + 1);
        items.splice(index..index, copies.iter().copied());
        Ok(())
    }

    pub fn remove_collection_item(
        &mut self,
        collection: Uuid,
        item: Uuid,
    ) -> Result<bool, OrganizationError> {
        let items = self.standard_items_mut(collection)?;
        let len = items.len();
        items.retain(|id| *id != item);
        Ok(items.len() != len)
    }

    /// Moves a reference to its final zero-based position.
    pub fn move_collection_item(
        &mut self,
        collection: Uuid,
        item: Uuid,
        position: usize,
    ) -> Result<(), OrganizationError> {
        let items = self.standard_items_mut(collection)?;
        let from = items
            .iter()
            .position(|id| *id == item)
            .ok_or(OrganizationError::MissingReference)?;
        if position >= items.len() {
            return Err(OrganizationError::InvalidPosition);
        }
        let item = items.remove(from);
        items.insert(position, item);
        Ok(())
    }

    pub fn update_search_query(
        &mut self,
        collection: Uuid,
        value: impl Into<String>,
    ) -> Result<(), OrganizationError> {
        let CollectionKind::Search { query, .. } = &mut self.collection_mut(collection)?.kind
        else {
            return Err(OrganizationError::WrongCollectionKind);
        };
        *query = value.into();
        Ok(())
    }

    pub fn update_search_options(
        &mut self,
        collection: Uuid,
        value: SearchOptions,
    ) -> Result<(), OrganizationError> {
        let CollectionKind::Search { options, .. } = &mut self.collection_mut(collection)?.kind
        else {
            return Err(OrganizationError::WrongCollectionKind);
        };
        *options = value;
        Ok(())
    }

    pub fn replace_search_criteria(
        &mut self,
        id: Uuid,
        query: String,
        options: SearchOptions,
    ) -> Result<(), OrganizationError> {
        let collection = self.collection_mut(id)?;
        if !matches!(collection.kind, CollectionKind::Search { .. }) {
            return Err(OrganizationError::WrongCollectionKind);
        }
        collection.kind = CollectionKind::search_with_options(query, options);
        Ok(())
    }

    pub fn keywords(&self) -> &[Keyword] {
        &self.keywords
    }

    pub fn find_or_create_keyword(&mut self, name: &str) -> Uuid {
        let name = name.trim();
        let normalized = name.to_lowercase();
        self.keywords.iter()
            .find(|keyword| keyword.name.trim().to_lowercase() == normalized)
            .map(|keyword| keyword.id)
            .unwrap_or_else(|| self.create_keyword(name))
    }

    pub fn create_keyword(&mut self, name: impl Into<String>) -> Uuid {
        let id = Uuid::new_v4();
        self.keywords.push(Keyword {
            id,
            name: name.into(),
            color: None,
        });
        id
    }

    pub fn rename_keyword(
        &mut self,
        id: Uuid,
        name: impl Into<String>,
    ) -> Result<(), OrganizationError> {
        let keyword = self
            .keywords
            .iter_mut()
            .find(|keyword| keyword.id == id)
            .ok_or(OrganizationError::MissingKeyword)?;
        keyword.name = name.into();
        Ok(())
    }

    pub fn set_keyword_color(
        &mut self,
        id: Uuid,
        color: [u8; 3],
    ) -> Result<(), OrganizationError> {
        let keyword = self
            .keywords
            .iter_mut()
            .find(|keyword| keyword.id == id)
            .ok_or(OrganizationError::MissingKeyword)?;
        keyword.color = Some(color);
        Ok(())
    }

    pub fn remove_keyword(&mut self, id: Uuid) -> bool {
        let len = self.keywords.len();
        self.keywords.retain(|keyword| keyword.id != id);
        self.assignments.retain(|_, items| {
            items.retain(|keyword| *keyword != id);
            !items.is_empty()
        });
        self.keywords.len() != len
    }

    pub fn assign_keyword(&mut self, item: Uuid, keyword: Uuid) -> Result<bool, OrganizationError> {
        if !self.keywords.iter().any(|entry| entry.id == keyword) {
            return Err(OrganizationError::MissingKeyword);
        }
        let assigned = self.assignments.entry(item).or_default();
        if assigned.contains(&keyword) {
            return Ok(false);
        }
        assigned.push(keyword);
        Ok(true)
    }

    pub fn unassign_keyword(&mut self, item: Uuid, keyword: Uuid) -> bool {
        let Some(assigned) = self.assignments.get_mut(&item) else {
            return false;
        };
        let len = assigned.len();
        assigned.retain(|id| *id != keyword);
        let changed = assigned.len() != len;
        if assigned.is_empty() {
            self.assignments.remove(&item);
        }
        changed
    }

    pub fn item_keywords(&self, item: Uuid) -> impl Iterator<Item = &Keyword> {
        self.assignments
            .get(&item)
            .into_iter()
            .flatten()
            .filter_map(|id| self.keywords.iter().find(|keyword| keyword.id == *id))
    }

    pub(crate) fn copy_item_references(
        &self,
        destination: &mut Option<Self>,
        copied_ids: &BTreeMap<Uuid, Uuid>,
    ) {
        for (&original, &copied) in copied_ids {
            for keyword in self.item_keywords(original) {
                let destination = destination.get_or_insert_with(Self::default);
                let existing = destination
                    .keywords
                    .iter()
                    .find(|candidate| candidate.name == keyword.name)
                    .map(|candidate| candidate.id);
                let keyword_id = existing.unwrap_or_else(|| {
                    let id = destination.create_keyword(&keyword.name);
                    if let Some(color) = keyword.color {
                        destination
                            .set_keyword_color(id, color)
                            .expect("destination keyword exists");
                    }
                    id
                });
                destination
                    .assign_keyword(copied, keyword_id)
                    .expect("destination keyword exists");
            }
            for bookmark in self.bookmarks_for(Some(original)) {
                let target = match &bookmark.target {
                    ReferenceTarget::Item(id) => {
                        let Some(&copied_target) = copied_ids.get(id) else {
                            continue;
                        };
                        ReferenceTarget::Item(copied_target)
                    }
                    url if valid_bookmark_target(url).is_ok() => url.clone(),
                    _ => continue,
                };
                destination
                    .get_or_insert_with(Self::default)
                    .add_bookmark(Some(copied), &bookmark.title, target)
                    .expect("validated bookmark target");
            }
        }
    }

    pub(crate) fn duplicate_document_references(&mut self, original: Uuid, copied: Uuid) {
        let keywords: Vec<_> = self
            .item_keywords(original)
            .map(|keyword| keyword.id)
            .collect();
        for keyword in keywords {
            self.assign_keyword(copied, keyword)
                .expect("keyword already exists in this project");
        }
        let bookmarks: Vec<_> = self
            .bookmarks_for(Some(original))
            .cloned()
            .map(|mut bookmark| {
                bookmark.id = Uuid::new_v4();
                bookmark.owner = Some(copied);
                bookmark
            })
            .collect();
        self.bookmarks.extend(bookmarks);
    }

    pub fn bookmarks_for(&self, owner: Option<Uuid>) -> impl Iterator<Item = &Bookmark> {
        self.bookmarks
            .iter()
            .filter(move |bookmark| bookmark.owner == owner)
    }

    pub fn add_bookmark(
        &mut self,
        owner: Option<Uuid>,
        title: impl Into<String>,
        target: ReferenceTarget,
    ) -> Result<Uuid, OrganizationError> {
        valid_bookmark_target(&target)?;
        let id = Uuid::new_v4();
        self.bookmarks.push(Bookmark {
            id,
            owner,
            title: title.into(),
            title_formatting: Vec::new(),
            target,
        });
        Ok(id)
    }

    pub fn set_bookmark_title_formatting(
        &mut self,
        id: Uuid,
        formatting: Vec<crate::rich_text::FormatSpan>,
    ) {
        if let Some(bookmark) = self.bookmarks.iter_mut().find(|bookmark| bookmark.id == id) {
            bookmark.title_formatting = formatting;
        }
    }

    pub fn rename_bookmark(&mut self, id: Uuid, title: String) -> bool {
        let Some(bookmark) = self.bookmarks.iter_mut().find(|bookmark| bookmark.id == id) else {
            return false;
        };
        if title == bookmark.title {
            return false;
        }
        let mut rich = crate::rich_text::RichText::from_spans(
            &bookmark.title,
            bookmark.title_formatting.clone(),
        );
        rich.reconcile(&bookmark.title, &title);
        bookmark.title = title;
        bookmark.title_formatting = rich.spans().to_vec();
        true
    }

    pub fn remove_bookmark(&mut self, id: Uuid) -> bool {
        let len = self.bookmarks.len();
        self.bookmarks.retain(|bookmark| bookmark.id != id);
        self.bookmarks.len() != len
    }

    /// Moves a bookmark to its final zero-based position within its owner's list.
    pub fn move_bookmark(&mut self, id: Uuid, position: usize) -> Result<(), OrganizationError> {
        let from = self
            .bookmarks
            .iter()
            .position(|bookmark| bookmark.id == id)
            .ok_or(OrganizationError::MissingReference)?;
        let owner = self.bookmarks[from].owner;
        let destination = self
            .bookmarks
            .iter()
            .enumerate()
            .filter(|(_, bookmark)| bookmark.owner == owner)
            .nth(position)
            .map(|(index, _)| index)
            .ok_or(OrganizationError::InvalidPosition)?;
        let bookmark = self.bookmarks.remove(from);
        self.bookmarks.insert(destination, bookmark);
        Ok(())
    }

    /// Revalidates persisted external destinations before they are handed off to a browser.
    pub fn bookmark_target(&self, id: Uuid) -> Result<&ReferenceTarget, OrganizationError> {
        let bookmark = self
            .bookmarks
            .iter()
            .find(|bookmark| bookmark.id == id)
            .ok_or(OrganizationError::MissingReference)?;
        valid_bookmark_target(&bookmark.target)?;
        Ok(&bookmark.target)
    }

    fn collection_mut(&mut self, id: Uuid) -> Result<&mut Collection, OrganizationError> {
        self.collections
            .iter_mut()
            .find(|collection| collection.id == id)
            .ok_or(OrganizationError::MissingCollection)
    }

    fn standard_items_mut(&mut self, id: Uuid) -> Result<&mut Vec<Uuid>, OrganizationError> {
        match &mut self.collection_mut(id)?.kind {
            CollectionKind::Standard { items } => Ok(items),
            CollectionKind::Search { .. } => Err(OrganizationError::WrongCollectionKind),
        }
    }
}

fn valid_bookmark_target(target: &ReferenceTarget) -> Result<(), OrganizationError> {
    if let ReferenceTarget::External(address) = target
        && local_bookmark_file(address).is_some()
    {
        return Ok(());
    }
    target.validate()
}

pub fn local_bookmark_file(address: &str) -> Option<std::path::PathBuf> {
    let url = url::Url::parse(address).ok()?;
    if url.scheme() != "file"
        || url.host_str().is_some_and(|host| host != "localhost")
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    url.to_file_path().ok()
}

fn valid_web_address(address: &str) -> bool {
    if address
        .chars()
        .any(|character| character.is_whitespace() || character.is_control() || character == '\\')
    {
        return false;
    }
    let Some((scheme, remainder)) = address.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return false;
    }
    let authority = remainder.split(['/', '?', '#']).next().unwrap_or_default();
    if let Some(ip) = authority.strip_prefix('[') {
        return ip.split_once(']').is_some_and(|(ip, suffix)| {
            ip.parse::<Ipv6Addr>().is_ok()
                && (suffix.is_empty() || suffix.strip_prefix(':').is_some_and(valid_port))
        });
    }
    let host = match authority.split_once(':') {
        Some((host, port)) if valid_port(port) => host,
        Some(_) => return false,
        None => authority,
    };
    host.strip_suffix('.')
        .unwrap_or(host)
        .split('.')
        .all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn valid_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|byte| byte.is_ascii_digit())
        && port.parse::<u16>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_collection_removal_and_reorder_leave_tree_items_intact() {
        let tree = BTreeMap::from([
            (Uuid::new_v4(), "Original document"),
            (Uuid::new_v4(), "Other document"),
        ]);
        let mut ids = tree.keys().copied();
        let first = ids.next().unwrap();
        let second = ids.next().unwrap();
        let mut organization = Organization::default();
        let collection = organization.create_collection("Drafts", CollectionKind::standard());
        assert_eq!(
            organization.add_collection_item(collection, first),
            Ok(true)
        );
        assert_eq!(
            organization.add_collection_item(collection, first),
            Ok(false)
        );
        assert_eq!(
            organization.add_collection_item(collection, second),
            Ok(true)
        );
        organization
            .move_collection_item(collection, second, 0)
            .unwrap();
        assert_eq!(
            organization.collection(collection).unwrap().kind,
            CollectionKind::Standard {
                items: vec![second, first]
            }
        );
        assert_eq!(
            organization.remove_collection_item(collection, first),
            Ok(true)
        );
        assert_eq!(
            organization.collection(collection).unwrap().kind,
            CollectionKind::Standard {
                items: vec![second]
            }
        );
        assert!(tree.contains_key(&first));
    }

    #[test]
    fn search_collection_preserves_explicit_query_and_accepts_query_edits() {
        let mut organization = Organization::default();
        let collection =
            organization.create_collection("Saved search", CollectionKind::search("Alpha"));
        organization
            .update_search_query(collection, "Alpha beta")
            .unwrap();
        assert_eq!(
            organization.collection(collection).unwrap().kind,
            CollectionKind::search("Alpha beta")
        );
        assert_eq!(
            organization.add_collection_item(collection, Uuid::new_v4()),
            Err(OrganizationError::WrongCollectionKind)
        );
    }

    #[test]
    fn renaming_shared_keyword_updates_all_assigned_items() {
        let mut organization = Organization::default();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        let keyword = organization.create_keyword("First name");
        organization.assign_keyword(first, keyword).unwrap();
        organization.assign_keyword(second, keyword).unwrap();
        organization.rename_keyword(keyword, "New name").unwrap();
        for item in [first, second] {
            let words: Vec<_> = organization.item_keywords(item).collect();
            assert_eq!(
                words,
                vec![&Keyword {
                    id: keyword,
                    name: "New name".into(),
                    color: None,
                }]
            );
        }
        assert!(organization.unassign_keyword(first, keyword));
        assert!(organization.item_keywords(first).next().is_none());
        assert_eq!(organization.item_keywords(second).count(), 1);
        assert!(organization.remove_keyword(keyword));
        assert!(organization.item_keywords(second).next().is_none());
    }

    #[test]
    fn bookmarks_resolve_and_reorder_within_their_own_scope() {
        let mut organization = Organization::default();
        let item = Uuid::new_v4();
        let link = ReferenceTarget::External("https://example.org:443/notes?q=alpha#part-1".into());
        let project_first = organization
            .add_bookmark(None, "Readme", link.clone())
            .unwrap();
        let item_bookmark = organization
            .add_bookmark(Some(item), "Source", link.clone())
            .unwrap();
        let project_second = organization
            .add_bookmark(None, "Draft", ReferenceTarget::Item(item))
            .unwrap();
        organization.move_bookmark(project_first, 1).unwrap();
        assert_eq!(
            organization
                .bookmarks_for(None)
                .map(|bookmark| bookmark.id)
                .collect::<Vec<_>>(),
            [project_second, project_first],
        );
        assert_eq!(organization.bookmarks_for(Some(item)).count(), 1);
        assert_eq!(organization.bookmark_target(item_bookmark), Ok(&link));
        assert_eq!(
            organization.bookmark_target(project_second),
            Ok(&ReferenceTarget::Item(item))
        );
        assert!(organization.remove_bookmark(item_bookmark));
        assert_eq!(
            organization.bookmark_target(item_bookmark),
            Err(OrganizationError::MissingReference)
        );
    }

    #[test]
    fn external_bookmarks_reject_unsafe_or_malformed_destinations() {
        let mut organization = Organization::default();
        for address in [
            "javascript:alert(1)",
            "file://remote.example/tmp/local",
            "data:text/html,abc",
            "//example.org",
            "https:///no-host",
            "https://user@example.org/path",
            "https://example.org:99999",
            "https://example.org\\another",
            "https://bad host.example",
            "https://example.org/\n",
        ] {
            let link = ReferenceTarget::External(address.into());
            assert_eq!(
                organization.add_bookmark(None, "Bad link", link),
                Err(OrganizationError::InvalidExternalLink),
                "{address}"
            );
        }
        assert_eq!(organization.bookmarks_for(None).count(), 0);
        assert!(
            ReferenceTarget::External("HTTP://[::1]:8080/path".into())
                .validate()
                .is_ok()
        );

        let legacy_id = Uuid::new_v4();
        organization.bookmarks.push(Bookmark {
            id: legacy_id,
            owner: None,
            title: "Invalid restored bookmark".into(),
            title_formatting: Vec::new(),
            target: ReferenceTarget::External("file://remote.example/tmp/local".into()),
        });
        assert_eq!(
            organization.bookmark_target(legacy_id),
            Err(OrganizationError::InvalidExternalLink)
        );
    }
}
