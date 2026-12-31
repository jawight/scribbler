use std::borrow::Cow;

use crate::{
    print::{MANUSCRIPT_PAGE_BREAK, ScriptMarginNumber},
    rich_text::{ParagraphKeep, ParagraphStyle, paragraph_breaks},
    scriptwriting::{MarginNumbering, ScriptFormat},
};

use super::{CompileFormat, CompileRenderer, CompileSection};

impl CompileRenderer<'_> {
    pub fn page_script_numbers(&self) -> &[ScriptMarginNumber] {
        &self.page_script_numbers
    }

    pub(super) fn number_script_ranges(
        &mut self,
        items: &[CompileSection<'_>],
        sections: &[Cow<'_, str>],
    ) {
        if !matches!(
            self.settings.format,
            CompileFormat::Print | CompileFormat::Pdf
        ) || !items.iter().any(|section| {
            self.settings.layout(self.project, section.item).has_body()
                && !section.item.text.is_empty()
                && section
                    .item
                    .script
                    .as_ref()
                    .is_some_and(|script| script.enabled())
        }) {
            return;
        }
        let format = self
            .project
            .script_format
            .as_ref()
            .unwrap_or_else(|| ScriptFormat::fallback_screenplay());
        let mut next_number = 0;
        let mut styles = self.page_paragraphs.iter().peekable();
        let mut offset = 0;
        for section in sections {
            let mut previous = None;
            let mut breaks = paragraph_breaks(section).peekable();
            let limit = offset + section.len();
            while let Some(style) = styles.next_if(|style| style.start < limit) {
                let Some(local) = style.start.checked_sub(offset) else {
                    continue;
                };
                while breaks.peek().is_some_and(|line| line.end <= local) {
                    breaks.next();
                }
                let line_end = breaks.peek().map_or(section.len(), |line| line.start);
                let range_end = breaks.peek().map_or(section.len(), |line| line.end);
                let Some(first) = section.get(local..line_end) else {
                    continue;
                };
                let content = first.trim_start_matches(MANUSCRIPT_PAGE_BREAK);
                let start = offset + line_end - content.len();
                let content = content
                    .split(MANUSCRIPT_PAGE_BREAK)
                    .next()
                    .unwrap_or_default();
                if content.is_empty() {
                    previous = None;
                    continue;
                }
                let repeated = previous.is_some_and(|(end, prior): (usize, &ParagraphStyle)| {
                    if end != local || first.starts_with(MANUSCRIPT_PAGE_BREAK) {
                        return false;
                    }
                    let mut prior = prior.format.clone();
                    prior.keep_with_next = ParagraphKeep::Off;
                    let mut current = style.format.clone();
                    current.keep_with_next = ParagraphKeep::Off;
                    prior == current
                });
                previous = Some((range_end, style));
                if repeated {
                    continue;
                }
                let Some(role) = format.matching_paragraph_role(style.format.clone()) else {
                    continue;
                };
                let placement = format.margin_numbering(role);
                if placement == MarginNumbering::Off {
                    continue;
                }
                next_number += 1;
                if matches!(placement, MarginNumbering::Historical(_)) {
                    continue;
                }
                let font = self
                    .page_fonts
                    .get(
                        self.page_fonts
                            .partition_point(|span| span.range.end <= start),
                    )
                    .filter(|span| span.range.contains(&start))
                    .map(|span| span.format.clone());
                self.page_script_numbers.push(ScriptMarginNumber {
                    paragraph: style.start,
                    start,
                    end: start + content.len(),
                    left: matches!(placement, MarginNumbering::Left | MarginNumbering::Both),
                    right: matches!(placement, MarginNumbering::Right | MarginNumbering::Both),
                    number: next_number,
                    font,
                });
            }
            offset = limit + 1;
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests;
