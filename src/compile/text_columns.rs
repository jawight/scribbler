use super::{CompileFormat, CompileSection, CompileSectionRole, RenderedSection};
use crate::project::Kind;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnStart {
    #[default]
    FirstPage,
    AfterFirstDocument,
    AfterFrontMatter,
}

impl ColumnStart {
    pub fn label(self) -> &'static str {
        match self {
            Self::FirstPage => "On first page",
            Self::AfterFirstDocument => "After first document",
            Self::AfterFrontMatter => "After front matter",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct TextColumns {
    pub enabled: bool,
    pub start: ColumnStart,
    pub count: u8,
    pub gap_twips: u16,
}

impl Default for TextColumns {
    fn default() -> Self {
        Self {
            enabled: false,
            start: ColumnStart::FirstPage,
            count: 2,
            gap_twips: 360,
        }
    }
}

impl CompileFormat {
    pub fn supports_text_columns(self) -> bool {
        matches!(self, Self::Rtf | Self::Docx | Self::Odt)
    }
}

#[derive(Clone, Copy)]
pub(super) struct ColumnLayout {
    pub count: u8,
    pub gap_twips: u16,
    pub initial: bool,
}

impl TextColumns {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub(super) fn apply(
        self,
        sections: &[CompileSection<'_>],
        rendered: &mut [(uuid::Uuid, RenderedSection<'_>)],
    ) {
        let emitted = |index: usize| rendered[index].1.has_word_content();
        let earliest = match self.start {
            ColumnStart::FirstPage => 0,
            ColumnStart::AfterFirstDocument => {
                let Some(first) = sections
                    .iter()
                    .position(|section| section.item.kind == Kind::Text)
                else {
                    return;
                };
                first + 1
            }
            ColumnStart::AfterFrontMatter => (0..sections.len())
                .rfind(|&index| {
                    sections[index].role == CompileSectionRole::FrontMatter && emitted(index)
                })
                .map_or(0, |index| index + 1),
        };
        let begins_manuscript = self.start == ColumnStart::AfterFrontMatter && earliest > 0;
        let Some(index) = (earliest..sections.len()).find(|&index| {
            emitted(index)
                && (!begins_manuscript || sections[index].role == CompileSectionRole::MainText)
        }) else {
            return;
        };
        rendered[index].1.column_layout = Some(ColumnLayout {
            count: self.count,
            gap_twips: self.gap_twips,
            initial: !(0..index).any(emitted),
        });
    }
}

#[cfg(test)]
mod tests;
