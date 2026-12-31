use super::{CompilePreset, CompileSettings, EbookSeparator, SectionLayout};
use crate::project::{Item, Kind};

impl CompileSettings {
    /// Curated layout choices for the active ebook preset.
    pub fn ebook_layouts(&self) -> Option<&'static [SectionLayout]> {
        use SectionLayout::*;
        if !self.format.is_ebook() {
            return None;
        }
        match self.preset() {
            CompilePreset::Ebook => Some(&[
                Title,
                TitleAndText,
                EbookSectionText,
                EbookNumberedSection,
                EbookSubHeading,
            ]),
            CompilePreset::EbookScreenplay => Some(&[EbookScriptText, EbookScriptTitlePage]),
            CompilePreset::EbookOutlineDocument => Some(&[
                Synopsis,
                TitleAndSynopsis,
                Title,
                EbookNumberedSynopsis,
                EbookNumberedSynopsisRestart,
            ]),
            _ => None,
        }
    }

    pub(super) fn ebook_default_layout(&self, item: &Item) -> Option<SectionLayout> {
        if !self.format.is_ebook() {
            return None;
        }
        match (self.preset(), item.kind) {
            (CompilePreset::EbookScreenplay, Kind::Text) => Some(SectionLayout::EbookScriptText),
            (CompilePreset::EbookOutlineDocument, _) => Some(SectionLayout::TitleAndSynopsis),
            _ => None,
        }
    }

    pub(super) fn ebook_separator(
        &self,
        previous: (SectionLayout, Kind),
        current: (SectionLayout, Kind),
    ) -> &EbookSeparator {
        use EbookSeparator::*;
        use SectionLayout::*;
        let (previous_layout, previous_kind) = previous;
        let (current_layout, current_kind) = current;
        let rules = &self.ebook_separators;
        let previous_override = rules.layouts.get(&previous_layout);
        let current_override = rules.layouts.get(&current_layout);
        let matched = previous_layout == current_layout;
        previous_override
            .and_then(|layout| layout.after.as_ref())
            .or(match previous_layout {
                EbookScriptTitlePage => Some(&SectionBreak),
                EbookSubHeading if !matched => Some(&SingleReturn),
                _ => None,
            })
            .or_else(|| {
                current_override.and_then(|layout| {
                    if matched {
                        layout.between.as_ref()
                    } else {
                        layout.before.as_ref()
                    }
                })
            })
            .unwrap_or(match current_layout {
                EbookSectionText | EbookNumberedSection | EbookSubHeading => &EmptyLine,
                EbookScriptTitlePage => &SectionBreak,
                _ if self.preset() == CompilePreset::EbookScreenplay
                    && current_layout != EbookScriptTitlePage
                    && current_kind == Kind::Text
                    && previous_kind == Kind::Text
                    && rules.default == SectionBreak =>
                {
                    &SingleReturn
                }
                _ => &rules.default,
            })
    }
}

impl SectionLayout {
    pub(super) fn number_ebook_content(self, number: &mut usize) -> Option<usize> {
        if self == Self::EbookNumberedSynopsisRestart {
            *number = 0;
        }
        match self {
            Self::EbookNumberedSection
            | Self::EbookNumberedSynopsis
            | Self::EbookNumberedSynopsisRestart => {
                *number += 1;
                Some(*number)
            }
            _ => None,
        }
    }
}

pub(super) fn script_paragraphs(item: &Item) -> Vec<(usize, crate::scriptwriting::Element)> {
    let Some(script) = item.script.as_ref().filter(|script| script.enabled()) else {
        return Vec::new();
    };
    crate::ebook::paragraph_starts(&item.text)
        .enumerate()
        .map(|(row, start)| (start, script.kind(row)))
        .collect()
}

#[cfg(test)]
mod tests;
