use std::{collections::BTreeSet, ops::Range};

use crate::{
    project::Item,
    rich_text::{AnnotationKind, FormatSpan, IMAGE_MARKER, RichText},
};

use super::{markdown_footnotes::Footnotes, markdown_rich_text};

/// Render ordered manuscript ranges as a single plain-text MultiMarkdown selection.
pub fn copy_selection_markdown<'a>(
    ranges: impl IntoIterator<Item = (&'a Item, Range<usize>)>,
) -> Option<String> {
    let selections = ranges
        .into_iter()
        .map(|(item, range)| item.text.get(range.clone()).map(|text| (item, range, text)))
        .collect::<Option<Vec<_>>>()?;
    if selections.iter().all(|(_, _, text)| text.is_empty()) {
        return None;
    }

    let mut notes = Footnotes::default();
    for (_, _, text) in &selections {
        notes.reserve(text);
    }
    let mut output = String::new();
    for (item, range, text) in selections {
        let snippet = render_snippet(text, range, item.rich_text.as_ref(), &mut notes);
        append_snippet(&mut output, &snippet);
    }
    if let Some(definitions) = notes.definitions() {
        append_snippet(&mut output, &definitions);
    }
    Some(output)
}

fn append_snippet(output: &mut String, snippet: &str) {
    if snippet.is_empty() {
        return;
    }
    if !output.is_empty() && !output.ends_with("\n\n") {
        if !output.ends_with(['\n', '\r']) {
            output.push('\n');
        }
        output.push('\n');
    }
    output.push_str(snippet);
}

fn intersect(range: &Range<usize>, selection: &Range<usize>) -> Option<Range<usize>> {
    let start = range.start.max(selection.start);
    let end = range.end.min(selection.end);
    (start < end).then(|| start - selection.start..end - selection.start)
}

fn render_snippet<'a>(
    text: &'a str,
    selection: Range<usize>,
    rich: Option<&'a RichText>,
    notes: &mut Footnotes<'a>,
) -> String {
    let spans = rich.map_or(&[][..], RichText::spans);
    let formats: Vec<_> = spans[spans.partition_point(|span| span.range.end <= selection.start)..]
        .iter()
        .take_while(|span| span.range.start < selection.end)
        .filter_map(|span| {
            intersect(&span.range, &selection).map(|range| FormatSpan {
                range,
                format: span.format,
            })
        })
        .collect();
    let formats = markdown_rich_text::spans(&formats, text, &BTreeSet::new());
    let body = markdown_rich_text::Body {
        text,
        formats: &formats,
        escape: true,
    };
    let preserved = rich.map_or(&[][..], RichText::preserved_ranges);
    let preserved: Vec<_> = preserved
        [preserved.partition_point(|range| range.end <= selection.start)..]
        .iter()
        .take_while(|range| range.start < selection.end)
        .filter_map(|range| intersect(range, &selection))
        .collect();

    let mut edits: Vec<_> = text
        .match_indices(IMAGE_MARKER)
        .map(|(offset, marker)| (offset..offset + marker.len(), None))
        .collect();
    for note in rich.into_iter().flat_map(RichText::annotations) {
        let Some(range) = intersect(&note.range, &selection) else {
            continue;
        };
        match note.kind {
            AnnotationKind::Comment => {}
            AnnotationKind::Footnote if note.range.end <= selection.end => {
                edits.push((range.end..range.end, Some((note.body.as_str(), note.kind))));
            }
            AnnotationKind::Footnote => {}
            AnnotationKind::InlineAnnotation => edits.push((range, None)),
            AnnotationKind::InlineFootnote => {
                let content = &text[range.clone()];
                edits.push((range, Some((content, note.kind))));
            }
        }
    }
    edits.sort_by_key(|(range, _)| (range.start, range.end));

    let mut output = String::new();
    let mut at = 0;
    for (range, note) in edits {
        write_range(&body, &preserved, &mut output, at..range.start);
        if range.start >= at
            && let Some((content, kind)) = note
        {
            output.push_str(&notes.reference(content, kind));
        }
        at = at.max(range.end);
    }
    write_range(&body, &preserved, &mut output, at..text.len());
    output
}

fn write_range(
    body: &markdown_rich_text::Body<'_>,
    preserved: &[Range<usize>],
    output: &mut String,
    range: Range<usize>,
) {
    if range.is_empty() {
        return;
    }
    let mut at = range.start;
    for raw in preserved[preserved.partition_point(|raw| raw.end <= at)..]
        .iter()
        .take_while(|raw| raw.start < range.end)
    {
        let start = raw.start.max(at);
        if start > at {
            body.write(output, at..start, false);
        }
        let end = raw.end.min(range.end);
        output.push_str(&body.text[start..end]);
        at = end;
    }
    if at < range.end {
        body.write(output, at..range.end, false);
    }
}
