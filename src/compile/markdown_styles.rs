use super::markdown_rich_text::remap_spans;
use crate::rich_text::{CharacterFormat, FormatSpan, NamedStyle, RichText, StyleKind};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, ops::Range};
use uuid::Uuid;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct MarkdownStyleRule {
    pub remove: bool,
    pub prefix: String,
    pub suffix: String,
    pub paragraph_prefix: String,
    pub paragraph_suffix: String,
}

impl MarkdownStyleRule {
    pub(super) fn matches(&self, predicate: fn(&str) -> bool) -> bool {
        !self.remove
            && [
                &self.prefix,
                &self.suffix,
                &self.paragraph_prefix,
                &self.paragraph_suffix,
            ]
            .into_iter()
            .any(|affix| predicate(affix))
    }
}

#[derive(Default)]
pub(super) struct NamedStyles {
    spans: Vec<FormatSpan>,
    kinds: BTreeMap<Uuid, StyleKind>,
    soft_breaks: Vec<usize>,
}

pub(super) struct Affix {
    pub position: usize,
    pub opening: bool,
    pub text: String,
}

impl Affix {
    pub fn remap(&mut self, edit: &Range<usize>, new_len: usize) {
        if self.position <= edit.start {
            return;
        }
        self.position = if self.position >= edit.end {
            self.position - edit.len() + new_len
        } else if self.opening {
            edit.start
        } else {
            edit.start + new_len
        };
    }
}

impl NamedStyles {
    pub fn new(
        rich: &RichText,
        text: &str,
        styles: &[NamedStyle],
        rules: &BTreeMap<Uuid, MarkdownStyleRule>,
        additional: &[Uuid],
    ) -> Self {
        let kinds = styles
            .iter()
            .filter(|style| rules.contains_key(&style.id) || additional.contains(&style.id))
            .map(|style| (style.id, style.kind))
            .collect::<BTreeMap<_, _>>();
        if kinds.is_empty() {
            return Self::default();
        }
        let mut spans = Vec::<FormatSpan>::new();
        for span in rich.spans() {
            let Some(style) = span
                .format
                .named_style
                .filter(|style| kinds.contains_key(style))
            else {
                continue;
            };
            if span.range.is_empty() || text.get(span.range.clone()).is_none() {
                continue;
            }
            if let Some(last) = spans.last_mut() {
                if last.range.end > span.range.start {
                    continue;
                }
                if last.range.end == span.range.start && last.format.named_style == Some(style) {
                    last.range.end = span.range.end;
                    continue;
                }
            }
            spans.push(FormatSpan {
                range: span.range.clone(),
                format: CharacterFormat {
                    named_style: Some(style),
                    ..Default::default()
                },
            });
        }
        Self {
            spans,
            kinds,
            soft_breaks: rich.soft_breaks().to_vec(),
        }
    }

    pub fn remap(&mut self, edit: &Range<usize>, new_len: usize) {
        remap_spans(&mut self.spans, edit, new_len);
        self.soft_breaks.retain_mut(|offset| {
            if *offset < edit.start {
                return true;
            }
            if *offset < edit.end {
                return false;
            }
            *offset = *offset - edit.len() + new_len;
            true
        });
    }

    pub(super) fn spans(&self) -> &[FormatSpan] {
        &self.spans
    }

    pub fn removals(&self, rules: &BTreeMap<Uuid, MarkdownStyleRule>) -> Vec<Range<usize>> {
        self.spans
            .iter()
            .filter_map(|span| {
                rules
                    .get(&span.format.named_style?)
                    .filter(|rule| rule.remove)?;
                Some(span.range.clone())
            })
            .collect()
    }

    pub fn affixes(&self, text: &str, rules: &BTreeMap<Uuid, MarkdownStyleRule>) -> Vec<Affix> {
        let mut affixes = Vec::new();
        for span in &self.spans {
            let Some(style) = span.format.named_style else {
                continue;
            };
            let Some(rule) = rules.get(&style).filter(|rule| !rule.remove) else {
                continue;
            };
            let paragraph = self.kinds[&style].is_paragraph();
            let lines = self.lines(text, &span.range, paragraph);
            if paragraph {
                let (Some(first), Some(last)) = (lines.first(), lines.last()) else {
                    continue;
                };
                push(&mut affixes, first.start, true, &rule.prefix);
                for line in &lines {
                    push(&mut affixes, line.start, true, &rule.paragraph_prefix);
                    push(&mut affixes, line.end, false, &rule.paragraph_suffix);
                }
                push(&mut affixes, last.end, false, &rule.suffix);
            } else {
                for line in lines {
                    push(&mut affixes, line.start, true, &rule.prefix);
                    push(&mut affixes, line.end, false, &rule.suffix);
                }
            }
        }
        affixes.sort_by_key(|affix| (affix.position, affix.opening));
        affixes
    }

    fn lines(&self, text: &str, range: &Range<usize>, paragraph: bool) -> Vec<Range<usize>> {
        let mut start = range.start;
        let mut lines = Vec::new();
        for offset in text[range.clone()]
            .match_indices('\n')
            .map(|(offset, _)| range.start + offset)
            .filter(|offset| !paragraph || self.soft_breaks.binary_search(offset).is_err())
            .chain(std::iter::once(range.end))
        {
            let mut end = offset;
            if end > start && text.as_bytes()[end - 1] == b'\r' {
                end -= 1;
            }
            if !text[start..end].trim().is_empty() {
                lines.push(start..end);
            }
            start = offset + 1;
        }
        lines
    }
}

fn push(affixes: &mut Vec<Affix>, position: usize, opening: bool, text: &str) {
    if !text.is_empty() {
        affixes.push(Affix {
            position,
            opening,
            text: text.to_owned(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        compile::{
            CompileFormat, CompileSection, CompileSectionRole, CompileSettings, MarkdownSyntax,
            Replacement,
        },
        organization::ReferenceTarget,
        project::Project,
        rich_text::FormatChange,
    };

    #[test]
    fn markdown_paragraph_affixes_keep_marked_soft_breaks_in_one_paragraph() {
        let text = "First\ncontinued\r\n\r\nSecond.";
        let mut project = Project::new("Fixture");
        let style = project.formatting.save_style(
            "Paragraph",
            StyleKind::Paragraph,
            CharacterFormat::default(),
        );
        let mut rich = RichText::default();
        assert!(
            project
                .formatting
                .apply_style(style, &mut rich, text, 0..text.len())
        );
        assert!(rich.mark_soft_break(text, "First".len()));
        let item = &mut project.items[0].children[0];
        item.text = text.into();
        item.rich_text = Some(rich);
        let mut settings = CompileSettings {
            format: CompileFormat::Markdown,
            ..Default::default()
        };
        settings.markdown_project_metadata.0.clear();
        settings.markdown.style_rules.insert(
            style,
            MarkdownStyleRule {
                prefix: "<outer>".into(),
                suffix: "</outer>".into(),
                paragraph_prefix: "<p>".into(),
                paragraph_suffix: "</p>".into(),
                ..Default::default()
            },
        );
        let sections = settings
            .renderer(&project, &project.title)
            .render_sections(&[CompileSection {
                item: &project.items[0].children[0],
                role: CompileSectionRole::MainText,
            }]);
        assert_eq!(
            sections[0],
            "<outer><p>First\ncontinued</p>\r\n\r\n<p>Second.</p></outer>"
        );
    }

    #[test]
    fn named_markdown_rules_wrap_runs_and_remove_text_before_placeholder_evaluation() {
        let source =
            "Before <$n>.\r\nα TOKEN <$n>.\r\n\r\nβ Link\r\nAfter <$n>.\r\nfoo\nbar\n# [raw]\n";
        let mut project = Project::new("Fixture");
        let paragraph = project.formatting.save_style(
            "Quote",
            StyleKind::Paragraph,
            CharacterFormat::default(),
        );
        let character = project.formatting.save_style(
            "Token",
            StyleKind::Character,
            CharacterFormat::default(),
        );
        let raw =
            project
                .formatting
                .save_style("Raw", StyleKind::Character, CharacterFormat::default());
        let mut rich = RichText::default();
        let range = |needle: &str| {
            let start = source.find(needle).unwrap();
            start..start + needle.len()
        };
        let paragraph_range = range("α TOKEN <$n>.\r\n\r\nβ Link");
        for (style, range) in [
            (paragraph, paragraph_range),
            (character, range("foo\nbar")),
            (raw, range("# [raw]")),
        ] {
            assert!(
                project
                    .formatting
                    .apply_style(style, &mut rich, source, range)
            );
        }
        assert!(rich.apply(source, range("TOKEN"), FormatChange::Bold(true)));
        assert!(rich.set_link(
            source,
            range("Link"),
            ReferenceTarget::External("https://example.test".into())
        ));
        let table = rich
            .insert_table_at(source, range("After").start, 1, 1)
            .unwrap();
        assert!(rich.table_mut(table).unwrap().set_cell(0, 0, "Table <$n>"));
        let item = &mut project.items[0].children[0];
        item.text = source.into();
        item.rich_text = Some(rich);

        let mut settings = CompileSettings {
            format: CompileFormat::Markdown,
            ..Default::default()
        };
        settings.markdown_project_metadata.0.clear();
        settings.markdown.convert_rich_text = true;
        settings.markdown.convert_links = true;
        settings.markdown.raw_markup_styles.insert(raw);
        settings.markdown.style_rules.insert(
            paragraph,
            MarkdownStyleRule {
                prefix: "<outer <$n>>".into(),
                suffix: "</outer>".into(),
                paragraph_prefix: "<p>".into(),
                paragraph_suffix: "</p>".into(),
                ..Default::default()
            },
        );
        settings.markdown.style_rules.insert(
            character,
            MarkdownStyleRule {
                prefix: "<token>".into(),
                suffix: "</token>".into(),
                paragraph_prefix: "ignored".into(),
                ..Default::default()
            },
        );
        settings.markdown.style_rules.insert(
            raw,
            MarkdownStyleRule {
                prefix: "<raw>".into(),
                suffix: "</raw>".into(),
                ..Default::default()
            },
        );
        settings.replacements.push(Replacement {
            enabled: true,
            find: "TOKEN".into(),
            replace: "déjà".into(),
            ..Default::default()
        });
        settings.save_new_format("Style rules").unwrap();
        let mut restored: CompileSettings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        restored.markdown.style_rules.clear();
        assert!(restored.apply_saved_format("Style rules"));
        assert_eq!(restored.markdown.style_rules, settings.markdown.style_rules);
        let export = |settings: &CompileSettings| {
            settings
                .renderer(&project, &project.title)
                .render_sections(&[CompileSection {
                    item: &project.items[0].children[0],
                    role: CompileSectionRole::MainText,
                }])[0]
                .to_string()
        };
        for syntax in [MarkdownSyntax::MultiMarkdown, MarkdownSyntax::Pandoc] {
            restored.markdown.syntax = syntax;
            assert_eq!(
                export(&restored),
                concat!(
                    "Before 1.\r\n<outer 2><p>α **déjà** 3.</p>\r\n\r\n",
                    "<p>β [Link](https://example.test)</p></outer>\r\n\n",
                    "| Table 4 |\n| :--- |\n\n",
                    "After 5.\r\n<token>foo</token>\n<token>bar</token>\n<raw># [raw]</raw>\n",
                )
            );
        }
        restored
            .markdown
            .style_rules
            .get_mut(&paragraph)
            .unwrap()
            .remove = true;
        assert_eq!(
            export(&restored),
            concat!(
                "Before 1.\r\n\n| Table 2 |\n| :--- |\n\n",
                "After 3.\r\n<token>foo</token>\n<token>bar</token>\n<raw># [raw]</raw>\n",
            )
        );
    }
}
