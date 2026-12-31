use super::{CompileFormat, CompileRenderer, SectionLayout};
use crate::{
    print::MANUSCRIPT_PAGE_BREAK,
    project::{Item, Kind},
    rich_text::{ParagraphAlignment, ParagraphFormat, ParagraphStyle, paragraph_breaks},
};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, collections::BTreeMap, ops::Range};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionSeparator {
    #[default]
    Single,
    Double,
    PageBreak,
    Custom(String),
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct SectionSeparatorSet {
    pub before: SectionSeparator,
    pub between: SectionSeparator,
    pub after: SectionSeparator,
    pub after_enabled: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct SectionSeparators {
    pub folder: SectionSeparatorSet,
    pub text: SectionSeparatorSet,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub layouts: BTreeMap<SectionLayout, SectionSeparatorSet>,
}

impl CompileFormat {
    pub fn supports_section_separators(self) -> bool {
        matches!(self, Self::PlainText | Self::Print | Self::Pdf)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Group {
    Layout(SectionLayout),
    Folder,
    Text,
}

pub(super) struct Rules<'a> {
    group: Group,
    choices: &'a SectionSeparatorSet,
}

impl<'a> Rules<'a> {
    pub(super) fn boundary_after(&self, previous: &Self) -> &'a SectionSeparator {
        if previous.choices.after_enabled {
            &previous.choices.after
        } else if self.group == previous.group {
            &self.choices.between
        } else {
            &self.choices.before
        }
    }
}

impl CompileRenderer<'_> {
    pub(super) fn separator_rules<'a>(
        &self,
        separators: &'a SectionSeparators,
        item: &Item,
    ) -> Rules<'a>
    where
        Self: 'a,
    {
        let (category, broad) = if item.kind == Kind::Folder {
            (Group::Folder, &separators.folder)
        } else {
            (Group::Text, &separators.text)
        };
        let layout = self
            .settings
            .assigned_layout(self.project, item)
            .filter(|layout| *layout != SectionLayout::AsIs);
        if let Some(SectionLayout::Custom(id)) = layout {
            return self
                .settings
                .custom_section_layout(id)
                .and_then(|definition| definition.separators.as_ref())
                .map_or(
                    Rules {
                        group: category,
                        choices: broad,
                    },
                    |choices| Rules {
                        group: Group::Layout(SectionLayout::Custom(id)),
                        choices,
                    },
                );
        }
        Rules {
            group: layout.map_or(category, Group::Layout),
            choices: layout
                .and_then(|layout| separators.layouts.get(&layout))
                .unwrap_or(broad),
        }
    }

    pub(super) fn apply_paged_separators<'a>(
        &mut self,
        items: &[super::CompileSection<'_>],
        sections: Vec<Cow<'a, str>>,
    ) -> Vec<Cow<'a, str>> {
        let settings = self.settings;
        let Some(separators) = settings
            .section_separators
            .as_ref()
            .filter(|_| matches!(settings.format, CompileFormat::Print | CompileFormat::Pdf))
        else {
            return sections;
        };
        if sections.is_empty() {
            return sections;
        }
        let mut text = String::new();
        let mut previous = None;
        let mut original_start = 0;
        let mut positions = Vec::new();
        let mut centered = Vec::new();
        for (index, section) in sections.iter().enumerate() {
            if let Some(item) = items.get(index) {
                if !section.is_empty() {
                    let rules = self.separator_rules(separators, item.item);
                    if let Some(previous) = previous.as_ref()
                        && let Some(custom) = rules
                            .boundary_after(previous)
                            .append(&mut text, section, true)
                    {
                        centered.extend(
                            std::iter::once(custom.start)
                                .chain(
                                    paragraph_breaks(&text[custom.clone()])
                                        .map(|line| custom.start + line.end),
                                )
                                .filter(|start| *start < custom.end)
                                .map(|start| ParagraphStyle {
                                    start,
                                    format: ParagraphFormat {
                                        alignment: ParagraphAlignment::Center,
                                        ..ParagraphFormat::default()
                                    },
                                }),
                        );
                    }
                    previous = Some(rules);
                }
            } else if !text.is_empty() {
                // Appended endnotes retain their separate join.
                text.push('\n');
            }
            positions.push((original_start, text.len()));
            text.push_str(section);
            original_start += section.len() + 1;
        }

        let offset = |original: usize| {
            let (old, new) =
                positions[positions.partition_point(|&(start, _)| start <= original) - 1];
            new + (original - old)
        };
        for note in &mut self.page_footnotes {
            note.offset = offset(note.offset);
        }
        for link in &mut self.pdf_proof_links {
            link.start = offset(link.start);
        }
        for style in &mut self.page_paragraphs {
            style.start = offset(style.start);
        }
        for range in self
            .page_formats
            .iter_mut()
            .map(|span| &mut span.range)
            .chain(self.page_fonts.iter_mut().map(|span| &mut span.range))
        {
            let start = offset(range.start);
            *range = start..start + range.len();
        }
        for number in &mut self.page_script_numbers {
            number.paragraph = offset(number.paragraph);
            let start = offset(number.start);
            number.end = start + (number.end - number.start);
            number.start = start;
        }
        self.page_paragraphs.extend(centered);
        self.page_paragraphs.sort_by_key(|style| style.start);
        vec![Cow::Owned(text)]
    }
}

impl SectionSeparator {
    pub(super) fn append(
        &self,
        output: &mut String,
        incoming: &str,
        paged: bool,
    ) -> Option<Range<usize>> {
        match self {
            Self::Single | Self::Double => {
                let count: usize = if matches!(self, Self::Single) { 1 } else { 2 };
                // Count existing CRLF as one boundary and keep authored line endings intact.
                let left = output.trim_end_matches(['\r', '\n']).len();
                let right = incoming.len() - incoming.trim_start_matches(['\r', '\n']).len();
                let joined_crlf = usize::from(output.ends_with('\r') && incoming.starts_with('\n'));
                let present = paragraph_breaks(&output[left..]).count()
                    + paragraph_breaks(&incoming[..right]).count()
                    - joined_crlf;
                for _ in 0..count.saturating_sub(present) {
                    output.push('\n');
                }
            }
            Self::PageBreak => {
                if !paged
                    || (!output.ends_with(MANUSCRIPT_PAGE_BREAK)
                        && !incoming.starts_with(MANUSCRIPT_PAGE_BREAK))
                {
                    output.push_str(MANUSCRIPT_PAGE_BREAK);
                }
            }
            Self::Custom(custom) => {
                if !output.ends_with(['\r', '\n']) {
                    output.push('\n');
                }
                let start = output.len();
                output.push_str(custom);
                let end = output.len();
                if !incoming.starts_with(['\r', '\n'])
                    && (custom.is_empty() || !output.ends_with(['\r', '\n']))
                {
                    output.push('\n');
                }
                return Some(start..end);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests;
