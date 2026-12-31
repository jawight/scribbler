use std::ops::Range;

use crate::{
    project::Item,
    rich_text::{FormatSpan, paragraph_breaks},
};

use super::{CompileFormat, CompileRenderer, RenderInput, includes::replace_formats};

impl<'a> CompileRenderer<'a> {
    pub(super) fn script_prefixes(&self, item: &Item) -> Vec<(usize, &'a str)> {
        if matches!(
            self.settings.format,
            CompileFormat::FinalDraft | CompileFormat::Fountain
        ) || !item.script.as_ref().is_some_and(|script| script.enabled())
        {
            return Vec::new();
        }
        let Some(format) = &self.project.script_format else {
            return Vec::new();
        };
        let print = matches!(
            self.settings.format,
            CompileFormat::Print | CompileFormat::Pdf
        );
        let rich = item.rich_text.as_ref();
        let soft_breaks = rich.map_or(&[][..], |rich| rich.soft_breaks());
        std::iter::once(0)
            .chain(
                paragraph_breaks(&item.text)
                    .filter(|line| soft_breaks.binary_search(&line.start).is_err())
                    .map(|line| line.end),
            )
            .filter_map(|start| {
                let paragraph = rich.and_then(|rich| rich.paragraph_style_at(start));
                let role = format.matching_paragraph_role(paragraph.unwrap_or_default())?;
                let details = &format.custom_element(role)?.details;
                let prefix = details.compile_prefix.as_str();
                let insertion = if print {
                    let remaining = &item.text[start..];
                    let content = remaining.trim_start_matches(crate::print::MANUSCRIPT_PAGE_BREAK);
                    item.text.len() - content.len()
                } else {
                    start
                };
                (!prefix.is_empty() && (!details.compile_prefix_print_only || print))
                    .then_some((insertion, prefix))
            })
            .collect()
    }
}

impl RenderInput<'_> {
    pub(super) fn apply_script_prefixes(
        &mut self,
        prefixes: &[(usize, &str)],
        offset: usize,
        removals: &[Range<usize>],
    ) {
        let first = prefixes.partition_point(|(start, _)| *start < offset);
        let end = prefixes.partition_point(|(start, _)| *start <= offset + self.text.len());
        let mut removals = removals.iter().rev().peekable();
        for &(start, prefix) in prefixes[first..end].iter().rev() {
            let start = start - offset;
            // An inline note can cover a paragraph break. Prefixes inside its
            // deleted range leave with that range.
            while let Some(range) = removals.next_if(|range| range.start > start) {
                self.replace_match(range, "", false);
            }
            if removals
                .peek()
                .is_some_and(|range| range.start < start && start < range.end)
            {
                continue;
            }
            let formats = inherited_span(&self.formats, start, prefix.len());
            let fonts = inherited_span(&self.fonts, start, prefix.len());
            while let Some(range) = removals.next_if(|range| range.start == start) {
                self.replace_match(range, "", false);
            }
            self.text.to_mut().insert_str(start, prefix);
            let insertion = start..start + prefix.len();
            self.remap_anchors(&(start..start), prefix.len(), true, true);
            for note in &mut self.annotations {
                if note.end == insertion.end && !note.kind.is_inline() {
                    note.end = start;
                }
            }
            insert_inherited_span(&mut self.formats, insertion.clone(), formats);
            insert_inherited_span(&mut self.fonts, insertion, fonts);
        }
        for range in removals {
            self.replace_match(range, "", false);
        }
        if first < end {
            self.annotations.sort_by_key(|note| note.end);
        }
    }
}

fn inherited_span<T: Clone>(
    spans: &[FormatSpan<T>],
    start: usize,
    length: usize,
) -> Vec<FormatSpan<T>> {
    let index = spans.partition_point(|span| span.range.end <= start);
    spans
        .get(index)
        .filter(|span| span.range.contains(&start))
        .map(|span| FormatSpan {
            range: 0..length,
            format: span.format.clone(),
        })
        .into_iter()
        .collect()
}

fn insert_inherited_span<T: Clone + PartialEq>(
    spans: &mut Vec<FormatSpan<T>>,
    range: Range<usize>,
    inherited: Vec<FormatSpan<T>>,
) {
    let start = spans.partition_point(|span| span.range.end <= range.start);
    replace_formats(spans, range, inherited);
    let mut index = start.saturating_sub(1);
    while index + 1 < spans.len() && index <= start {
        if spans[index].range.end == spans[index + 1].range.start
            && spans[index].format == spans[index + 1].format
        {
            spans[index].range.end = spans.remove(index + 1).range.end;
        } else {
            index += 1;
        }
    }
}

#[cfg(test)]
mod tests;
