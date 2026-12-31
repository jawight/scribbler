//! Book timelines and shared series details.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{StoryBible, Timeline, valid_planning_image};
use crate::{project::Project, rich_text::InlineImage};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimelineScope {
    /// The standalone timeline, or the series arc once series planning is enabled.
    #[default]
    Main,
    Book(Uuid),
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Series {
    pub title: String,
    pub books: Vec<Book>,
    /// Book whose manuscript lives in this project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manuscript_book: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Book {
    pub id: Uuid,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub genre: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub premise: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub theme: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<InlineImage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline: Option<Timeline>,
}

impl Book {
    pub fn new(title: String) -> Self {
        Self {
            id: Uuid::new_v4(),
            title,
            genre: String::new(),
            premise: String::new(),
            theme: String::new(),
            cover: None,
            timeline: None,
        }
    }
}

impl Series {
    pub fn book(&self, id: Uuid) -> Option<&Book> {
        self.books.iter().find(|book| book.id == id)
    }

    pub fn book_mut(&mut self, id: Uuid) -> Option<&mut Book> {
        self.books.iter_mut().find(|book| book.id == id)
    }

    pub(crate) fn validate(&self, bible: &StoryBible) -> Result<(), &'static str> {
        let mut ids = HashSet::new();
        if self.title.trim().is_empty()
            || self.books.is_empty()
            || self
                .manuscript_book
                .is_some_and(|id| self.book(id).is_none())
            || self.books.iter().any(|book| {
                book.title.trim().is_empty()
                    || !ids.insert(book.id)
                    || book
                        .cover
                        .as_ref()
                        .is_some_and(|image| !valid_planning_image(image))
            })
        {
            return Err("invalid series, book or cover");
        }
        if bible.records.iter().any(|record| {
            let mut unique = HashSet::new();
            record
                .books
                .iter()
                .any(|id| !unique.insert(*id) || !ids.contains(id))
        }) {
            return Err("invalid story bible book association");
        }
        Ok(())
    }
}

impl Project {
    pub fn planning_books(&self) -> &[Book] {
        self.story_series
            .as_ref()
            .map_or(&[], |series| &series.books)
    }

    pub fn planning_timeline(&self, scope: TimelineScope) -> Option<&Timeline> {
        match scope {
            TimelineScope::Main => self.timeline.as_ref(),
            TimelineScope::Book(id) => self.story_series.as_ref()?.book(id)?.timeline.as_ref(),
        }
    }

    pub fn planning_scope_title(&self, scope: TimelineScope) -> Option<&str> {
        let series = self.story_series.as_ref()?;
        Some(match scope {
            TimelineScope::Main => &series.title,
            TimelineScope::Book(id) => &series.book(id)?.title,
        })
    }

    pub fn planning_timelines(&self) -> impl Iterator<Item = (TimelineScope, &Timeline)> {
        self.timeline
            .iter()
            .map(|timeline| (TimelineScope::Main, timeline))
            .chain(
                self.planning_books().iter().filter_map(|book| {
                    Some((TimelineScope::Book(book.id), book.timeline.as_ref()?))
                }),
            )
    }
}
