use std::{cell::RefCell, collections::BTreeSet, ops::Range, vec::IntoIter};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    metadata::FieldValue,
    project::{Item, Kind, Project, ProjectError},
    regex_search::{Bounds, Match, Pattern},
    rich_text::RichText,
    scriptwriting::{ScriptDocument, ScriptFormat},
    word_edge_search::{self, Edge, Surface},
    writing::{self, DocumentFindOptions},
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplaceField {
    Titles,
    Text,
    Notes,
    Synopses,
    CustomMetadata,
    Snapshots,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplaceMode {
    #[default]
    Contains,
    WholeWords,
    StartsWith,
    EndsWith,
    Regex,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReplaceOptions {
    pub mode: ReplaceMode,
    pub case_sensitive: bool,
    pub selected_only: bool,
    pub fields: BTreeSet<ReplaceField>,
    pub ignore_diacritics: bool,
    pub skip_warning: bool,
}

impl Default for ReplaceOptions {
    fn default() -> Self {
        Self {
            mode: ReplaceMode::Contains,
            case_sensitive: false,
            selected_only: false,
            fields: BTreeSet::from([ReplaceField::Text]),
            skip_warning: false,
            ignore_diacritics: false,
        }
    }
}

/// Matches and representative excerpts from the exact edits staged for one field.
#[derive(Debug, Eq, PartialEq)]
pub struct ReplacementPreview {
    pub document: Uuid,
    pub field: ReplaceField,
    pub matches: usize,
    pub before: String,
    pub after: String,
}

/// A private project copy and one-pass traversal for Project Replace.
pub struct ProjectReplacement {
    original: Project,
    project: Project,
    query: String,
    replacement: String,
    regex: Option<Pattern>,
    options: ReplaceOptions,
    pending: IntoIter<Uuid>,
    script_format: ScriptFormat,
    total: usize,
    changed: Vec<Uuid>,
    preview: Vec<ReplacementPreview>,
}

impl ProjectReplacement {
    pub fn prepare(
        project: &Project,
        query: String,
        replacement: String,
        options: ReplaceOptions,
        selected: &[Uuid],
    ) -> Option<Self> {
        if query.is_empty() || options.fields.is_empty() {
            return None;
        }
        let regex = (options.mode == ReplaceMode::Regex)
            .then(|| Pattern::new(&query, options.case_sensitive))
            .flatten();
        let selected: BTreeSet<_> = selected.iter().copied().collect();
        let mut ids = Vec::new();
        visit_items(&project.items, &mut |item| {
            if !options.selected_only || selected.contains(&item.id) {
                ids.push(item.id);
            }
        });
        Some(Self {
            original: project.clone(),
            project: project.clone(),
            query,
            replacement,
            regex,
            options,
            total: ids.len(),
            pending: ids.into_iter(),
            changed: Vec::new(),
            preview: Vec::new(),
            script_format: project.script_format.clone().unwrap_or_default(),
        })
    }

    pub fn progress(&self) -> (usize, usize) {
        (self.total - self.pending.len(), self.total)
    }

    /// Processes at most one candidate. Returns whether another remains.
    pub fn step(&mut self) -> bool {
        if let Some(id) = self.pending.next()
            && let Some(item) = self.project.get_mut(id)
        {
            let request = Matcher {
                query: &self.query,
                replacement: &self.replacement,
                regex: self.regex.as_ref(),
                options: &self.options,
            };
            let preview = RefCell::new(&mut self.preview);
            if replace_item(
                item,
                &request.options.fields,
                &|field, text| {
                    let edits = request.edits(text);
                    if let Some(first) = edits.first() {
                        let mut rows = preview.borrow_mut();
                        if let Some(row) = rows
                            .last_mut()
                            .filter(|row| row.document == id && row.field == field)
                        {
                            row.matches += edits.len();
                        } else {
                            let (before, after) = replacement_excerpt(text, first);
                            rows.push(ReplacementPreview {
                                document: id,
                                field,
                                matches: edits.len(),
                                before,
                                after,
                            });
                        }
                    }
                    edits
                },
                &self.script_format,
            ) {
                self.changed.push(id);
            }
        }
        self.pending.len() != 0
    }

    pub fn selected_only(&self) -> bool {
        self.options.selected_only
    }

    pub fn still_matches(&self, project: &Project) -> bool {
        self.original == *project
    }

    pub fn preview(&self) -> &[ReplacementPreview] {
        &self.preview
    }

    pub fn finish(self) -> Result<(Project, Vec<Uuid>), ProjectError> {
        if self.pending.len() != 0 {
            return Err(ProjectError::Invalid("project replacement is incomplete"));
        }
        if !self.changed.is_empty() {
            self.project.validate()?;
        }
        Ok((self.project, self.changed))
    }
}

fn replacement_excerpt(text: &str, edit: &Match) -> (String, String) {
    let left = &text[..edit.range.start];
    let right = &text[edit.range.end..];
    let start = left
        .char_indices()
        .rev()
        .nth(39)
        .map_or(0, |(index, _)| index);
    let end = right
        .char_indices()
        .nth(40)
        .map_or(right.len(), |(index, _)| index);
    let prefix = &left[start..];
    let suffix = &right[..end];
    let leading = if start == 0 { "" } else { "…" };
    let trailing = if end == right.len() { "" } else { "…" };
    let excerpt = |value: &str| {
        let mut chars = value.chars();
        let mut value = chars.by_ref().take(80).collect::<String>();
        if chars.next().is_some() {
            value.push('…');
        }
        format!("{leading}{prefix}{value}{suffix}{trailing}")
    };
    (
        excerpt(&text[edit.range.clone()]),
        excerpt(&edit.replacement),
    )
}

fn visit_items(items: &[Item], visit: &mut impl FnMut(&Item)) {
    for item in items {
        visit(item);
        visit_items(&item.children, visit);
    }
}

struct Matcher<'a> {
    query: &'a str,
    replacement: &'a str,
    regex: Option<&'a Pattern>,
    options: &'a ReplaceOptions,
}

impl Matcher<'_> {
    fn edits(&self, text: &str) -> Vec<Match> {
        let edge = match self.options.mode {
            ReplaceMode::StartsWith => Some(Edge::Start),
            ReplaceMode::EndsWith => Some(Edge::End),
            _ => None,
        };
        let edits = if let Some(edge) = edge {
            self.word_edge_edits(text, edge)
        } else if self.options.mode == ReplaceMode::Regex {
            self.regex.map_or_else(Vec::new, |pattern| {
                pattern.matches(text, 0..text.len(), Bounds::Scoped, self.replacement)
            })
        } else {
            self.literal_ranges(text)
                .into_iter()
                .map(|range| Match {
                    range,
                    replacement: self.replacement.to_owned(),
                })
                .collect()
        };
        edits
            .into_iter()
            .filter(|edit| {
                text.get(edit.range.clone())
                    .is_some_and(|old| old != edit.replacement)
            })
            .collect()
    }

    fn word_edge_edits(&self, text: &str, edge: Edge) -> Vec<Match> {
        let options = word_edge_search::Options {
            edge,
            surface: Surface::Field,
            case_sensitive: self.options.case_sensitive,
            ignore_diacritics: self.options.ignore_diacritics,
        };
        let mut working = text.to_owned();
        let mut offset = 0;
        let mut original_offset = 0;
        let mut edits = Vec::new();
        while let Some(range) =
            word_edge_search::first_range(&working, self.query, offset..working.len(), options)
        {
            // The next search sees newly inserted boundary context but starts
            // after that insertion. Translate each result to the original text
            // so the update can still be applied precisely to its rich spans.
            let original_start = original_offset + range.start - offset;
            original_offset = original_start + range.len();
            offset = range.start + self.replacement.len();
            if working[range.clone()] != *self.replacement {
                edits.push(Match {
                    range: original_start..original_offset,
                    replacement: self.replacement.to_owned(),
                });
                working.replace_range(range, self.replacement);
            }
        }
        edits
    }

    fn literal_ranges(&self, text: &str) -> Vec<Range<usize>> {
        let options = DocumentFindOptions {
            case_sensitive: self.options.case_sensitive,
            whole_word: self.options.mode == ReplaceMode::WholeWords,
        };
        #[cfg(target_os = "macos")]
        if self.options.ignore_diacritics {
            return diacritic_insensitive_ranges(text, self.query, options);
        }
        writing::document_matches(text, self.query, 0..text.len(), options).unwrap_or_default()
    }
}

#[cfg(target_os = "macos")]
fn diacritic_insensitive_ranges(
    text: &str,
    query: &str,
    options: DocumentFindOptions,
) -> Vec<Range<usize>> {
    use objc2_foundation::{NSRange, NSString, NSStringCompareOptions};

    let source = NSString::from_str(text);
    let query = NSString::from_str(query);
    let mut flags = NSStringCompareOptions::DiacriticInsensitiveSearch;
    if !options.case_sensitive {
        flags |= NSStringCompareOptions::CaseInsensitiveSearch;
    }

    let mut offsets = Vec::with_capacity(text.len() + 1);
    for (byte, character) in text.char_indices() {
        offsets.push(Some(byte));
        if character.len_utf16() == 2 {
            offsets.push(None);
        }
    }
    offsets.push(Some(text.len()));

    let mut ranges = Vec::new();
    let mut start = 0;
    let end = offsets.len() - 1;
    while start < end {
        let found =
            source.rangeOfString_options_range(&query, flags, NSRange::new(start, end - start));
        if found.location > end || found.length == 0 || found.length > end - found.location {
            break;
        }
        // The search may omit an ignored combining mark from its returned
        // range. Remove the complete original grapheme during replacement.
        let found = source.rangeOfComposedCharacterSequencesForRange(found);
        start = found.location + found.length;
        if let (Some(from), Some(to)) = (offsets[found.location], offsets[start])
            && (!options.whole_word
                || !text[..from]
                    .chars()
                    .next_back()
                    .is_some_and(writing::is_word_character)
                    && !text[to..]
                        .chars()
                        .next()
                        .is_some_and(writing::is_word_character))
        {
            ranges.push(from..to);
        }
    }
    ranges
}

fn replace_string(text: &mut String, edits: Vec<Match>) -> bool {
    let changed = !edits.is_empty();
    for Match { range, replacement } in edits.into_iter().rev() {
        text.replace_range(range, &replacement);
    }
    changed
}

fn replace_string_with(text: &mut String, edits: &impl Fn(&str) -> Vec<Match>) -> bool {
    replace_string(text, edits(text))
}

impl Project {
    pub fn apply_template_substitutions(&mut self, author: &crate::compile::AuthorInfo) {
        use ReplaceField::*;
        let fields = BTreeSet::from([Titles, Text, Notes, Synopses, CustomMetadata]);
        let format = self.script_format.clone().unwrap_or_default();
        let title = &self.title;
        let edits = |text: &str| {
            let mut pending = text.match_indices("<$").peekable();
            let mut matches = Vec::new();
            while let Some((start, _)) = pending.next() {
                let rest = &text[start + 2..];
                let Some(close) = rest.find('>') else { break };
                let end = start + 2 + close + 1;
                if pending.peek().is_some_and(|(next, _)| *next < end) {
                    continue;
                }
                let tag = &rest[..close];
                let value = if tag.eq_ignore_ascii_case("projectname")
                    || tag.eq_ignore_ascii_case("projecttitle")
                {
                    Some(std::borrow::Cow::Borrowed(title.as_str()))
                } else {
                    author.resolve(tag).filter(|value| !value.is_empty())
                };
                if let Some(value) = value {
                    matches.push(Match {
                        range: start..end,
                        replacement: value.into_owned(),
                    });
                }
            }
            matches
        };
        let mut pending: Vec<_> = self.items.iter_mut().collect();
        while let Some(item) = pending.pop() {
            replace_item(item, &fields, &|_, text| edits(text), &format);
            pending.extend(&mut item.children);
        }
    }
}

fn replace_item(
    item: &mut Item,
    fields: &BTreeSet<ReplaceField>,
    field_edits: &impl Fn(ReplaceField, &str) -> Vec<Match>,
    format: &ScriptFormat,
) -> bool {
    use ReplaceField::*;
    let mut changed = false;
    for &field in fields {
        let edits = &|text: &str| field_edits(field, text);
        let field_changed = match field {
            Titles => {
                !matches!(item.kind, Kind::Draft | Kind::Research | Kind::Trash)
                    && replace_string_with(&mut item.title, edits)
            }
            Text => replace_body(
                &mut item.text,
                &mut item.rich_text,
                &mut item.script,
                edits,
                format,
            ),
            Notes => replace_notes(item, edits),
            Synopses => item
                .synopsis
                .as_mut()
                .is_some_and(|synopsis| replace_string_with(synopsis, edits)),
            CustomMetadata => {
                let mut changed = false;
                for value in item.metadata.custom.values_mut() {
                    if let FieldValue::Text(text) = value {
                        changed |= replace_string_with(text, edits);
                    }
                }
                changed
            }
            Snapshots => {
                let mut changed = false;
                for snapshot in &mut item.text_snapshots {
                    changed |= replace_body(
                        &mut snapshot.text,
                        &mut snapshot.rich_text,
                        &mut snapshot.script,
                        edits,
                        format,
                    );
                }
                changed
            }
        };
        if field_changed {
            match field {
                Text => item.mark_body_modified(),
                Synopses => item.mark_synopsis_modified(),
                Notes => item.mark_notes_modified(),
                _ => item.mark_modified(),
            }
            changed = true;
        }
    }
    changed
}

fn replace_notes(item: &mut Item, edits: &impl Fn(&str) -> Vec<Match>) -> bool {
    let Some(notes) = item.notes.as_ref() else {
        return false;
    };
    let edits = edits(notes);
    let changed = !edits.is_empty();
    for edit in edits.into_iter().rev() {
        let mut updated = item.notes.as_deref().unwrap_or_default().to_owned();
        updated.replace_range(edit.range.clone(), &edit.replacement);
        item.set_notes(updated, Some(edit.range));
    }
    changed
}

fn replace_body(
    text: &mut String,
    rich: &mut Option<RichText>,
    script: &mut Option<ScriptDocument>,
    edits: &impl Fn(&str) -> Vec<Match>,
    format: &ScriptFormat,
) -> bool {
    let body_edits = edits(text);
    let mut changed = !body_edits.is_empty();
    for Match { range, replacement } in body_edits.into_iter().rev() {
        if let Some(rich) = rich {
            rich.reconcile_edit(text, range.clone(), &replacement);
        }
        let prior = script.as_ref().map(|_| text.clone());
        text.replace_range(range, &replacement);
        if let (Some(script), Some(prior)) = (script.as_mut(), prior) {
            script.reconcile(&prior, text, false, format);
        }
    }
    if let Some(rich) = rich {
        for note in rich.linked_annotations_mut() {
            for Match { range, replacement } in edits(&note.body).into_iter().rev() {
                let mut body = note.body.clone();
                body.replace_range(range.clone(), &replacement);
                note.update_body(body, Some(range), None);
                changed = true;
            }
        }
    }
    changed
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::{organization::ReferenceTarget, project::Snapshot, rich_text::AnnotationKind};

    fn start(
        project: &Project,
        query: &str,
        replacement: &str,
        fields: &[ReplaceField],
        selected: Option<&[Uuid]>,
    ) -> ProjectReplacement {
        ProjectReplacement::prepare(
            project,
            query.into(),
            replacement.into(),
            ReplaceOptions {
                mode: ReplaceMode::Regex,
                selected_only: selected.is_some(),
                fields: fields.iter().copied().collect(),
                ..ReplaceOptions::default()
            },
            selected.unwrap_or_default(),
        )
        .unwrap()
    }

    fn finish(mut staged: ProjectReplacement) -> (Project, Vec<Uuid>) {
        while staged.step() {}
        staged.finish().unwrap()
    }

    #[test]
    fn project_word_edge_replacement_edits_only_matching_substrings_and_resumes_after_insertion() {
        let mut project = Project::new("Word edges");
        let draft = project.items[0].id;
        let mut body = Item::new("Fixture", Kind::Text);
        let id = body.id;
        body.text = "cat scatter catapult cat-cat bobcat cat's".into();
        assert!(project.insert(body, draft, None));
        let replace = |project: &Project, mode, query: &str, replacement: &str| {
            finish(
                ProjectReplacement::prepare(
                    project,
                    query.into(),
                    replacement.into(),
                    ReplaceOptions {
                        mode,
                        case_sensitive: true,
                        ..ReplaceOptions::default()
                    },
                    &[],
                )
                .unwrap(),
            )
        };
        let (starts, changed) = replace(&project, ReplaceMode::StartsWith, "cat", "X");
        assert_eq!(changed, [id]);
        assert_eq!(
            starts.get(id).unwrap().text,
            "X scatter Xapult X-X bobcat X's"
        );
        let (ends, changed) = replace(&project, ReplaceMode::EndsWith, "cat", "X");
        assert_eq!(changed, [id]);
        assert_eq!(
            ends.get(id).unwrap().text,
            "X scatter catapult X-X bobX cat's"
        );

        project.get_mut(id).unwrap().text = "scatter".into();
        let (no_match, changed) = replace(&project, ReplaceMode::StartsWith, "cat", "X");
        assert!(changed.is_empty());
        assert_eq!(no_match.get(id).unwrap().text, "scatter");

        project.get_mut(id).unwrap().text = "catcat".into();
        let (staged, changed) = replace(&project, ReplaceMode::StartsWith, "cat", "cat ");
        assert_eq!(changed, [id]);
        assert_eq!(staged.get(id).unwrap().text, "cat cat ");
    }

    #[test]
    fn project_regex_matches_fields_and_explicit_nonrecursive_selection() {
        let mut project = Project::new("Replace");
        let draft = project.items[0].id;
        let folder = Item::new("Folder-12", Kind::Folder);
        let folder_id = folder.id;
        assert!(project.insert(folder, draft, None));
        let mut child = Item::new("Child-3", Kind::Text);
        let child_id = child.id;
        child.text = "Manuscript-7 link".into();
        child.notes = Some("Note-3 link".into());
        child.set_note_link(7..11, ReferenceTarget::Item(folder_id));
        let mut rich = RichText::default();
        rich.set_link(&child.text, 13..17, ReferenceTarget::Item(folder_id));
        let comment = rich
            .add_annotation(&child.text, 0..5, AnnotationKind::Comment, "Comment-6")
            .unwrap();
        let footnote = rich
            .add_annotation(&child.text, 13..17, AnnotationKind::Footnote, "Footnote-8")
            .unwrap();
        child.rich_text = Some(rich);
        assert!(project.insert(child, folder_id, None));
        let pattern = r"([A-Za-z]+)-(\d+)";
        let (project, changes) = finish(start(
            &project,
            pattern,
            "$2:$1",
            &[ReplaceField::Titles],
            Some(&[folder_id, folder_id]),
        ));
        assert_eq!(changes, [folder_id]);
        assert_eq!(project.get(folder_id).unwrap().title, "12:Folder");
        assert_eq!(project.get(child_id).unwrap().title, "Child-3");

        let (project, changes) = finish(start(
            &project,
            pattern,
            "$2::$1",
            &[ReplaceField::Text, ReplaceField::Notes],
            Some(&[child_id]),
        ));
        assert_eq!(changes, [child_id]);
        let child = project.get(child_id).unwrap();
        assert_eq!(child.title, "Child-3");
        assert_eq!(child.text, "7::Manuscript link");
        assert_eq!(child.notes.as_deref(), Some("3::Note link"));
        let rich = child.rich_text.as_ref().unwrap();
        assert_eq!(rich.links()[0].range, 14..18);
        assert_eq!(rich.links()[0].target, ReferenceTarget::Item(folder_id));
        assert_eq!(
            child.note_links()[0].target,
            ReferenceTarget::Item(folder_id)
        );
        assert_eq!(child.note_links()[0].range, 8..12);
        let annotations = rich.annotations();
        assert_eq!(
            (annotations[0].id, &*annotations[0].body),
            (comment, "6::Comment")
        );
        assert_eq!(
            (annotations[1].id, &*annotations[1].body),
            (footnote, "8::Footnote")
        );
    }

    #[test]
    fn project_regex_scans_nested_items_and_keeps_archived_and_live_fields_distinct() {
        let mut project = Project::new("Replace");
        let text_id = project.items[0].children[0].id;
        let custom_text = Uuid::new_v4();
        let custom_date = Uuid::new_v4();
        let text = project.get_mut(text_id).unwrap();
        text.text = "Live-5".into();
        text.metadata
            .custom
            .insert(custom_text, FieldValue::Text("Value-5".into()));
        text.metadata
            .custom
            .insert(custom_date, FieldValue::Date("Date-5".into()));
        let mut snapshot = Snapshot::new("Archive-5", "Archived-5".into());
        snapshot.captured_at_unix = Some(3);
        let mut rich = RichText::default();
        rich.add_annotation(
            &snapshot.text,
            0..1,
            AnnotationKind::Footnote,
            "ArchivedNote-5",
        );
        snapshot.rich_text = Some(rich);
        text.text_snapshots.push(snapshot);

        let mut nested = Item::new("Nested", Kind::Text);
        nested.synopsis = Some("Desc-5".into());
        let nested_id = nested.id;
        assert!(project.insert(nested, text_id, None));

        let (project, changes) = finish(start(
            &project,
            r"(\p{L}+)-(\d+)",
            "$2:$1",
            &[
                ReplaceField::CustomMetadata,
                ReplaceField::Snapshots,
                ReplaceField::Synopses,
            ],
            None,
        ));
        assert_eq!(changes, [text_id, nested_id]);
        let document = project.get(text_id).unwrap();
        assert_eq!(document.text, "Live-5");
        assert_eq!(
            document.metadata.custom[&custom_text],
            FieldValue::Text("5:Value".into())
        );
        assert_eq!(
            document.metadata.custom[&custom_date],
            FieldValue::Date("Date-5".into())
        );
        let snapshot = &document.text_snapshots[0];
        assert_eq!(snapshot.text, "5:Archived");
        assert_eq!(snapshot.title, "Archive-5");
        assert_eq!(snapshot.captured_at_unix, Some(3));
        assert_eq!(
            snapshot.rich_text.as_ref().unwrap().annotations()[0].body,
            "5:ArchivedNote"
        );
        assert_eq!(
            project.get(nested_id).unwrap().synopsis.as_deref(),
            Some("5:Desc")
        );
    }

    #[test]
    fn project_regex_stages_all_edits_and_never_rescans_replacement_text() {
        let mut project = Project::new("Replace");
        let draft = project.items[0].id;
        let first = project.items[0].children[0].id;
        project.get_mut(first).unwrap().text = "éclair-12\nFlan-5".into();
        let mut second_item = Item::new("Second", Kind::Text);
        second_item.text = "abc abc (".into();
        let second = second_item.id;
        assert!(project.insert(second_item, draft, None));
        let spec = [ReplaceField::Text];
        let scope = [first, second];

        let original = project.clone();
        let mut canceled = start(&project, "(?=.)", "_", &spec, Some(&scope));
        assert!(canceled.step());
        assert_eq!(canceled.progress(), (1, 2));
        assert!(canceled.finish().is_err());
        assert_eq!(project, original);

        let (project, changes) = finish(start(
            &project,
            r"^(\p{L}+)-(\d+)$",
            "$2:$1 <$0>",
            &spec,
            Some(&scope),
        ));
        assert_eq!(changes, [first]);
        assert_eq!(
            project.get(first).unwrap().text,
            "12:éclair <éclair-12>\n5:Flan <Flan-5>"
        );
        let (zero, changes) = finish(start(&project, "(?=a)", "_", &spec, Some(&[second])));
        assert_eq!(changes, [second]);
        assert_eq!(zero.get(second).unwrap().text, "_abc _abc (");
        let (expanded, changes) = finish(start(&project, "abc", "abcabc", &spec, Some(&[second])));
        assert_eq!(changes, [second]);
        assert_eq!(expanded.get(second).unwrap().text, "abcabc abcabc (");
        let (invalid, changes) = finish(start(&project, "(", "X", &spec, Some(&scope)));
        assert!(changes.is_empty());
        assert_eq!(invalid, project);
        let (deleted, changes) = finish(start(&project, "abc", "", &spec, Some(&[second])));
        assert_eq!(changes, [second]);
        assert_eq!(deleted.get(second).unwrap().text, "  (");
    }

    #[test]
    fn project_literal_diacritic_option_maps_native_ranges_back_to_utf8() {
        let ranges = diacritic_insensitive_ranges(
            "😀cafe\u{301} CAFÉ coffeeshop",
            "cafe",
            DocumentFindOptions {
                case_sensitive: false,
                whole_word: true,
            },
        );
        assert_eq!(ranges, [4..10, 11..16]);
    }
}
