use crate::{project::Item, rich_text::AnnotationKind};
use std::collections::HashMap;
use uuid::Uuid;

type NoteKey = (Uuid, Uuid);

#[derive(Default)]
pub(super) struct NamedFootnotes<'a> {
    paired: HashMap<NoteKey, Option<&'a str>>,
}

#[derive(Default)]
struct Candidates<'a> {
    marker: Option<NoteKey>,
    body: Option<(NoteKey, &'a str)>,
    ambiguous: bool,
}

impl<'a> NamedFootnotes<'a> {
    pub(super) fn new(items: impl Iterator<Item = &'a Item>) -> Self {
        let mut names = HashMap::<&str, Candidates<'a>>::new();
        for item in items {
            for note in item
                .rich_text
                .iter()
                .flat_map(|rich| rich.annotations())
                .filter(|note| note.kind == AnnotationKind::InlineFootnote)
            {
                let Some((name, body)) =
                    item.text.get(note.range.clone()).and_then(named_candidate)
                else {
                    continue;
                };
                let key = (item.id, note.id);
                let candidates = names.entry(name).or_default();
                candidates.ambiguous |= if body.is_empty() {
                    candidates.marker.replace(key).is_some()
                } else {
                    candidates.body.replace((key, body)).is_some()
                };
            }
        }

        let mut paired = HashMap::new();
        for candidates in names.into_values() {
            if !candidates.ambiguous
                && let (Some(marker), Some((body_key, body))) = (candidates.marker, candidates.body)
            {
                paired.insert(marker, Some(body));
                paired.insert(body_key, None);
            }
        }
        Self { paired }
    }

    pub(super) fn body(&self, item: Uuid, annotation: Uuid, source: &'a str) -> Option<&'a str> {
        self.paired
            .get(&(item, annotation))
            .copied()
            .unwrap_or_else(|| {
                let body = source.trim();
                (!body.is_empty()).then_some(body)
            })
    }
}

fn named_candidate(source: &str) -> Option<(&str, &str)> {
    let (name, body) = source.trim().strip_prefix('[')?.split_once(']')?;
    if name.trim().is_empty() || name.contains(['[', '\r', '\n']) {
        return None;
    }
    Some((name, body.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::Kind;

    fn marked_item(source: &str, kind: AnnotationKind) -> Item {
        let mut item = Item::new("Fixture", Kind::Text);
        item.text = source.into();
        item.rich_text
            .get_or_insert_with(Default::default)
            .add_annotation(source, 0..source.len(), kind, "")
            .unwrap();
        item
    }

    fn compiled_body<'a>(pairs: &NamedFootnotes<'a>, item: &'a Item) -> Option<&'a str> {
        let annotation = &item.rich_text.as_ref().unwrap().annotations()[0];
        pairs.body(item.id, annotation.id, &item.text)
    }

    #[test]
    fn named_footnotes_resolve_at_the_marker_even_when_the_body_comes_first() {
        let marker = marked_item("  [Réf 1]  ", AnnotationKind::InlineFootnote);
        let body = marked_item("[Réf 1]   Source detail.  ", AnnotationKind::InlineFootnote);
        let pairs = NamedFootnotes::new([&body, &marker].into_iter());
        assert_eq!(compiled_body(&pairs, &marker), Some("Source detail."));
        assert_eq!(compiled_body(&pairs, &body), None);
    }

    #[test]
    fn named_footnotes_leave_unpaired_and_ambiguous_marks_in_place() {
        for sources in [
            vec!["[Name]", "[name] Body."],
            vec!["[Name]", "[Name]", "[Name] Body."],
            vec!["[Name]", "[Name] Body.", "[Name] A different body."],
            vec!["[]", "[] Body."],
        ] {
            let items = sources
                .into_iter()
                .map(|source| marked_item(source, AnnotationKind::InlineFootnote))
                .collect::<Vec<_>>();
            let pairs = NamedFootnotes::new(items.iter());
            for item in &items {
                assert_eq!(compiled_body(&pairs, item), Some(item.text.as_str()));
            }
        }
    }

    #[test]
    fn named_footnotes_only_consider_included_inline_marks() {
        let marker = marked_item("[Name]", AnnotationKind::InlineFootnote);
        let excluded = marked_item("[Name] Excluded detail.", AnnotationKind::InlineFootnote);
        let linked = marked_item("[Name] Linked detail.", AnnotationKind::Footnote);
        let blank = marked_item("  ", AnnotationKind::InlineFootnote);
        let pairs = NamedFootnotes::new([&marker, &linked, &blank].into_iter());
        assert_eq!(compiled_body(&pairs, &marker), Some("[Name]"));
        assert_eq!(
            compiled_body(&pairs, &excluded),
            Some("[Name] Excluded detail.")
        );
        assert_eq!(compiled_body(&pairs, &blank), None);
    }
}
