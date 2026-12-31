use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

pub fn project_query_matches(query: &str, title: &str, text: &str) -> bool {
    let query = lowercased(query.trim());
    !query.is_empty() && (lowercased(title).contains(&query) || lowercased(text).contains(&query))
}

fn lowercased(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).collect()
}

pub fn word_count(text: &str) -> usize {
    let mut chars = text.chars().peekable();
    let mut in_word = false;
    let mut count = 0;
    while let Some(character) = chars.next() {
        if character.is_alphanumeric() {
            if !in_word {
                count += 1;
            }
            in_word = true;
        } else if !matches!(character, '\'' | '’' | '-')
            || !chars.peek().is_some_and(|next| next.is_alphanumeric())
        {
            in_word = false;
        }
    }
    count
}

pub fn compile_plain_text(sections: &[&str]) -> Vec<u8> {
    sections.join("\n").into_bytes()
}

pub fn write_plain_text(sections: &[&str], destination: &Path) -> io::Result<()> {
    write_output(&compile_plain_text(sections), destination)
}

pub fn write_markdown(sections: &[&str], destination: &Path) -> io::Result<()> {
    write_output(sections.join("\n\n").as_bytes(), destination)
}

pub fn write_output(data: &[u8], destination: &Path) -> io::Result<()> {
    write_output_with(destination, |file| file.write_all(data))
}

pub(crate) fn write_output_with(
    destination: &Path,
    populate: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    static NEXT_EXPORT: AtomicU64 = AtomicU64::new(0);

    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let (staged, mut file) = loop {
        let sequence = NEXT_EXPORT.fetch_add(1, Ordering::Relaxed);
        let staged = parent.join(format!(
            ".scribbler-compile-{}-{sequence}.tmp",
            std::process::id()
        ));
        if staged == destination {
            continue;
        }
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&staged)
        {
            Ok(file) => break (staged, file),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let prepared = populate(&mut file).and_then(|()| file.sync_all());
    drop(file);
    let result = prepared.and_then(|()| fs::rename(&staged, destination));
    if result.is_err() {
        // Cleanup is best-effort so the original write error is preserved.
        let _ = fs::remove_file(&staged);
    }
    result
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DocumentFindOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FindDirection {
    Forward,
    Backward,
}

/// Finds a literal match and wraps within the editable scope.
/// Ranges are UTF-8 byte offsets. An invalid scope or selection returns no result.
pub fn document_find(
    text: &str,
    query: &str,
    selection: Option<Range<usize>>,
    direction: FindDirection,
    scope: Option<Range<usize>>,
    options: DocumentFindOptions,
) -> Option<Range<usize>> {
    let scope = scope.unwrap_or(0..text.len());
    if let Some(selection) = &selection {
        text.get(selection.clone())?;
    }
    let matches = document_matches(text, query, scope, options)?;
    match direction {
        FindDirection::Forward => matches
            .iter()
            .find(|range| {
                selection
                    .as_ref()
                    .is_none_or(|selection| range.start >= selection.end)
            })
            .or_else(|| matches.first())
            .cloned(),
        FindDirection::Backward => matches
            .iter()
            .rev()
            .find(|range| {
                selection
                    .as_ref()
                    .is_none_or(|selection| range.end <= selection.start)
            })
            .or_else(|| matches.last())
            .cloned(),
    }
}

/// Replaces the selection only when it matches within the editable scope.
pub fn document_replace(
    text: &str,
    query: &str,
    replacement: &str,
    selection: Range<usize>,
    scope: Option<Range<usize>>,
    options: DocumentFindOptions,
) -> Option<(String, usize)> {
    text.get(selection.clone())?;
    let matches = document_matches(text, query, scope.unwrap_or(0..text.len()), options)?;
    let mut result = text.to_owned();
    if matches.contains(&selection) {
        result.replace_range(selection, replacement);
        Some((result, 1))
    } else {
        Some((result, 0))
    }
}

/// Returns the updated text and number of scoped literal replacements.
/// An invalid UTF-8 byte range returns no result.
pub fn document_replace_all(
    text: &str,
    query: &str,
    replacement: &str,
    scope: Option<Range<usize>>,
    options: DocumentFindOptions,
) -> Option<(String, usize)> {
    let matches = document_matches(text, query, scope.unwrap_or(0..text.len()), options)?;
    let mut result = text.to_owned();
    for range in matches.iter().rev() {
        result.replace_range(range.clone(), replacement);
    }
    Some((result, matches.len()))
}

/// Returns matches in the supplied UTF-8 byte scope.
pub fn document_matches(
    text: &str,
    query: &str,
    scope: Range<usize>,
    options: DocumentFindOptions,
) -> Option<Vec<Range<usize>>> {
    let scoped = text.get(scope.clone())?;
    if query.is_empty() {
        return Some(Vec::new());
    }

    let mut matches = Vec::new();
    let mut record_match = |start: usize, end: usize| {
        let start = scope.start + start;
        let end = scope.start + end;
        if !options.whole_word
            || (!text[..start]
                .chars()
                .next_back()
                .is_some_and(is_word_character)
                && !text[end..].chars().next().is_some_and(is_word_character))
        {
            matches.push(start..end);
        }
    };

    if options.case_sensitive {
        for (start, _) in scoped.match_indices(query) {
            record_match(start, start + query.len());
        }
    } else {
        let query = lowercased(query);
        let mut folded = String::new();
        let mut boundaries = Vec::new();
        for (offset, character) in scoped.char_indices() {
            boundaries.push((folded.len(), offset));
            folded.extend(character.to_lowercase());
        }
        boundaries.push((folded.len(), scoped.len()));

        let original_offset = |offset| {
            boundaries
                .binary_search_by_key(&offset, |&(folded, _)| folded)
                .ok()
                .map(|index| boundaries[index].1)
        };
        for (start, _) in folded.match_indices(&query) {
            if let (Some(start), Some(end)) =
                (original_offset(start), original_offset(start + query.len()))
            {
                record_match(start, end);
            }
        }
    }
    Some(matches)
}

pub(crate) fn is_word_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_query_matches_title_or_text_case_insensitively() {
        assert!(project_query_matches("alpha", "Draft", "Alpha beta."));
        assert!(project_query_matches("DRAFT", "Draft", "Alpha beta."));
        assert!(!project_query_matches("missing", "Draft", "Alpha beta."));
        assert!(!project_query_matches("  ", "Draft", "Alpha beta."));
    }

    #[test]
    fn word_count_handles_punctuation_and_unicode() {
        assert_eq!(word_count("Alpha beta."), 2);
        assert_eq!(word_count("café—a well-known writer’s café"), 5);
        assert_eq!(word_count("   …! 😀"), 0);
    }

    #[test]
    fn document_find_wraps_both_directions_at_utf8_offsets() {
        let text = "😀 Alpha alpha.";
        let first = 5..10;
        let last = 11..16;
        assert_eq!(
            document_find(
                text,
                "ALPHA",
                Some(last.clone()),
                FindDirection::Forward,
                None,
                Default::default()
            ),
            Some(first.clone())
        );
        assert_eq!(
            document_find(
                text,
                "alpha",
                Some(first),
                FindDirection::Backward,
                None,
                Default::default()
            ),
            Some(last)
        );
    }

    #[test]
    fn document_replacement_respects_scope_and_word_boundaries() {
        let text = "Alpha alphabet alpha ALPHA";
        let options = DocumentFindOptions {
            whole_word: true,
            ..Default::default()
        };
        assert_eq!(
            document_replace_all(text, "alpha", "$1", Some(6..20), options),
            Some(("Alpha alphabet $1 ALPHA".into(), 1))
        );
        assert_eq!(
            document_replace(text, "alpha", "$1", 21..26, None, options),
            Some(("Alpha alphabet alpha $1".into(), 1))
        );
        assert_eq!(
            document_replace_all("İstanbul", "i", "bad", None, Default::default()),
            Some(("İstanbul".into(), 0))
        );
    }

    #[test]
    fn compile_emits_exact_selected_utf8_bytes() {
        assert_eq!(compile_plain_text(&["Alpha beta."]), b"Alpha beta.");
        assert_eq!(compile_plain_text(&["é", "😀"]), "é\n😀".as_bytes());
        assert_eq!(compile_plain_text(&[]), b"");
    }

    #[test]
    fn writes_replace_existing_file_without_staging_artifacts() -> io::Result<()> {
        let directory =
            std::env::temp_dir().join(format!("scribbler-writing-test-{}", std::process::id()));
        fs::create_dir(&directory)?;
        let check = || -> io::Result<()> {
            let destination = directory.join("compile.txt");
            fs::write(&destination, b"prior export")?;
            write_plain_text(&["Alpha beta."], &destination)?;
            assert_eq!(fs::read(&destination)?, b"Alpha beta.");
            assert_eq!(fs::read_dir(&directory)?.count(), 1);
            let blocked_destination = directory.join("blocked");
            fs::create_dir(&blocked_destination)?;
            assert!(write_plain_text(&["unwritable"], &blocked_destination).is_err());
            assert_eq!(fs::read_dir(&directory)?.count(), 2);
            assert_eq!(fs::read(&destination)?, b"Alpha beta.");
            Ok(())
        };
        let result = check();
        fs::remove_dir_all(&directory)?;
        result
    }
}
