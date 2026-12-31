use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::Path,
};

use roxmltree::{Document, Node};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    project::Item,
    rich_text::{
        CharacterFormat, FontFormat, FormatChange, NamedStyle, ParagraphFormat, StyleKind,
        paragraph_breaks,
    },
};

use super::{read_member, text};

#[derive(Default)]
pub(super) struct Definitions {
    styles: Vec<NamedStyle>,
    by_source: HashMap<String, usize>,
}

impl Definitions {
    pub(super) fn into_styles(self) -> Vec<NamedStyle> {
        self.styles
    }

    pub(super) fn restore(&self, root: &Path, content: &Path, item: &mut Item) {
        let pairs = paired_markers(&item.text);
        if pairs.is_empty() {
            return;
        }
        let references = read_member(root, &content.with_extension("styles"))
            .ok()
            .flatten()
            .and_then(|bytes| String::from_utf8(bytes).ok());
        let slots: Vec<_> = references
            .as_deref()
            .into_iter()
            .flat_map(|ids| ids.trim_start_matches('\u{feff}').split(','))
            .map(|id| self.by_source.get(id).map(|&index| &self.styles[index]))
            .collect();

        let mut delimiters: Vec<_> = pairs
            .iter()
            .flat_map(|pair| [&pair.open, &pair.close])
            .collect();
        delimiters.sort_unstable_by_key(|range| range.start);
        let mut removed = 0;
        let offsets: HashMap<_, _> = delimiters
            .iter()
            .map(|range| {
                let offset = range.start - removed;
                removed += range.len();
                (range.start, offset)
            })
            .collect();

        let mut rich = item.rich_text.take().unwrap_or_default();
        for range in delimiters.into_iter().rev() {
            rich.reconcile_edit(&item.text, range.clone(), "");
            item.text.replace_range(range.clone(), "");
        }

        // Process character associations last so their precise selections do
        // not depend on paragraph boundaries or formatting runs.
        for pair in pairs {
            let start = offsets[&pair.open.start];
            let end = offsets[&pair.close.start];
            let paragraph_start = || {
                paragraph_breaks(&item.text[..start])
                    .next_back()
                    .map_or(0, |line| line.end)
                    .max(item.text[..start].rfind('\u{c}').map_or(0, |page| page + 1))
            };
            let style = pair
                .index
                .and_then(|index| slots.get(index).copied().flatten());
            let (start, change) = match pair.kind {
                MarkerKind::Paragraph => match style.filter(|style| style.kind.is_paragraph()) {
                    Some(style) => (paragraph_start(), FormatChange::NamedParagraph(style.id)),
                    None => continue,
                },
                MarkerKind::Heading => match pair.index.and_then(|index| u32::try_from(index).ok())
                {
                    Some(level) if level > 0 => {
                        (paragraph_start(), FormatChange::HeadingLevel(level))
                    }
                    _ => continue,
                },
                MarkerKind::Character => {
                    match style.filter(|style| style.kind == StyleKind::Character) {
                        Some(style) => (start, FormatChange::NamedCharacter(style.id)),
                        None => continue,
                    }
                }
            };
            rich.apply(&item.text, start..end, change);
        }
        item.rich_text = (rich != Default::default()).then_some(rich);
    }
}

pub(super) fn read_definitions(root: &Path) -> Definitions {
    let Some(bytes) = read_member(root, &root.join("Files/styles.xml"))
        .ok()
        .flatten()
    else {
        return Definitions::default();
    };
    let Ok(xml) = std::str::from_utf8(&bytes) else {
        return Definitions::default();
    };
    let Ok(document) = Document::parse(xml.trim_start_matches('\u{feff}')) else {
        return Definitions::default();
    };
    let root = document.root_element();
    if !root.has_tag_name("Styles") {
        return Definitions::default();
    }
    let mut seen = HashSet::new();
    let entries: Vec<_> = root
        .children()
        .filter(|entry| entry.has_tag_name("Style"))
        .filter_map(|entry| {
            let id = property(entry, "ID").filter(|id| !id.is_empty())?;
            let name = property(entry, "Name")?;
            let kind = match property(entry, "Type")?.to_ascii_lowercase().as_str() {
                "char" => StyleKind::Character,
                "para" => StyleKind::Paragraph,
                "para+char" => StyleKind::ParagraphAndCharacter,
                _ => return None,
            };
            seen.insert(id).then_some((entry, id, name, kind))
        })
        .collect();
    // Give existing UUIDs priority over deterministically derived opaque IDs.
    let mut used = HashSet::new();
    let source_uuids: Vec<_> = entries
        .iter()
        .map(|(_, id, _, _)| Uuid::parse_str(id).ok().filter(|id| used.insert(*id)))
        .collect();
    let mut definitions = Definitions::default();
    let mut next = Vec::new();
    for ((entry, source, name, kind), source_uuid) in entries.into_iter().zip(source_uuids) {
        let id = source_uuid.unwrap_or_else(|| allocate_id(source, &mut used));
        let (format, font, paragraph) = sample(text(entry, "Format"));
        definitions
            .by_source
            .insert(source.to_owned(), definitions.styles.len());
        definitions.styles.push(NamedStyle {
            id,
            name: name.to_owned(),
            kind,
            format,
            font,
            paragraph: kind.is_paragraph().then_some(paragraph),
            next_style: None,
            include_font_family: true,
            include_font_size: true,
        });
        next.push(property(entry, "Next"));
    }
    for (index, target) in next.into_iter().enumerate() {
        definitions.styles[index].next_style = target
            .and_then(|source| definitions.by_source.get(source))
            .map(|&target| definitions.styles[target].id);
    }
    definitions
}

fn property<'a>(entry: Node<'a, '_>, name: &str) -> Option<&'a str> {
    entry.attribute(name).or_else(|| text(entry, name))
}

#[cfg(target_os = "macos")]
fn sample(format: Option<&str>) -> (CharacterFormat, Option<FontFormat>, ParagraphFormat) {
    let Some((body, Some(rich))) =
        format.and_then(|rtf| super::macos_rtf::read(rtf.trim().as_bytes()).ok())
    else {
        return Default::default();
    };
    let mut delimiters: Vec<_> = paired_markers(&body)
        .into_iter()
        .flat_map(|pair| [pair.open, pair.close])
        .collect();
    delimiters.sort_unstable_by_key(|range| range.start);
    let mut authored = 0;
    for delimiter in delimiters {
        if delimiter.start != authored {
            break;
        }
        authored = delimiter.end;
    }
    if authored == body.len() {
        return Default::default();
    }

    let paragraph_start = paragraph_breaks(&body[..authored])
        .next_back()
        .map_or(0, |line| line.end);
    (
        rich.format_at(authored),
        rich.fonts()
            .iter()
            .find(|span| span.range.contains(&authored))
            .map(|span| span.format.clone()),
        rich.paragraph_style_at(paragraph_start).unwrap_or_default(),
    )
}

#[cfg(not(target_os = "macos"))]
fn sample(_format: Option<&str>) -> (CharacterFormat, Option<FontFormat>, ParagraphFormat) {
    Default::default()
}

fn allocate_id(source: &str, used: &mut HashSet<Uuid>) -> Uuid {
    for counter in 0u64.. {
        let mut hash = Sha256::new();
        hash.update(b"Scribbler Scrivener named style");
        hash.update(counter.to_be_bytes());
        hash.update(source.as_bytes());
        let digest = hash.finalize();
        let mut bytes = [0; 16];
        bytes.copy_from_slice(&digest[..16]);
        let id = uuid::Builder::from_custom_bytes(bytes).into_uuid();
        if used.insert(id) {
            return id;
        }
    }
    unreachable!("named style identity allocation exhausted")
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
enum MarkerKind {
    Paragraph,
    Heading,
    Character,
}

struct Pair {
    open: Range<usize>,
    close: Range<usize>,
    kind: MarkerKind,
    index: Option<usize>,
}

fn paired_markers(body: &str) -> Vec<Pair> {
    let mut opens: HashMap<_, Vec<_>> = HashMap::new();
    let mut pairs = Vec::new();
    for (start, _) in body.match_indices('<') {
        let suffix = &body[start + 1..];
        let Some(end) = suffix
            .find(['<', '>'])
            .filter(|&end| suffix.as_bytes()[end] == b'>')
        else {
            continue;
        };
        let token = &suffix[..end];
        let (closing, token) = token
            .strip_prefix('!')
            .map_or((false, token), |suffix| (true, suffix));
        let Some(token) = token.strip_prefix("$Scr_") else {
            continue;
        };
        let Some((code, digits)) = token.split_once("::") else {
            continue;
        };
        let kind = match code {
            "Cs" => MarkerKind::Character,
            "Ps" => MarkerKind::Paragraph,
            "H" => MarkerKind::Heading,
            _ => continue,
        };
        if digits.is_empty() || !digits.bytes().all(|digit| digit.is_ascii_digit()) {
            continue;
        }
        let range = start..start + end + 2;
        let pending = opens
            .entry((kind, digits.trim_start_matches('0')))
            .or_default();
        if closing {
            if let Some(open) = pending.pop() {
                pairs.push(Pair {
                    open,
                    close: range,
                    kind,
                    index: digits.parse().ok(),
                });
            }
        } else {
            pending.push(range);
        }
    }
    pairs.sort_unstable_by_key(|pair| (pair.kind, pair.open.start));
    pairs
}

#[cfg(test)]
mod tests;
