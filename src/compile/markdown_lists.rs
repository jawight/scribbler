use super::markdown_rich_text::Body;
use crate::rich_text::{FormatSpan, ListKind, ListPrefix, RichText};
use std::ops::Range;

#[derive(Default)]
pub(super) struct Lists {
    prefixes: Vec<ListPrefix>,
    soft_breaks: Vec<usize>,
}

pub(super) struct Edit {
    pub range: Range<usize>,
    pub replacement: String,
}

impl Lists {
    pub fn from_rich_text(rich: &RichText) -> Self {
        Self {
            prefixes: rich.list_prefixes().to_vec(),
            soft_breaks: rich.soft_breaks().to_vec(),
        }
    }

    pub fn remap(&mut self, edit: &Range<usize>, new_len: usize) {
        self.prefixes.retain_mut(|prefix| {
            if prefix.range.end <= edit.start {
                return true;
            }
            if prefix.range.start < edit.end {
                return false;
            }
            prefix.range.start = prefix.range.start - edit.len() + new_len;
            prefix.range.end = prefix.range.end - edit.len() + new_len;
            true
        });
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

    pub fn into_prefixes(mut self, text: &str) -> Vec<ListPrefix> {
        self.prefixes.retain(|prefix| prefix.is_valid(text));
        self.prefixes
    }

    pub fn edits(self, text: &str, formats: &[FormatSpan]) -> Vec<Edit> {
        let body = Body {
            text,
            formats,
            escape: false,
        };
        let mut edits = Vec::new();
        for (index, prefix) in self.prefixes.iter().enumerate() {
            let range = &prefix.range;
            if !prefix.is_valid(text)
                || prefix.depth > range.len()
                || body.overlaps_raw_markup(range)
                || edits
                    .last()
                    .is_some_and(|edit: &Edit| edit.range.end > range.start)
            {
                continue;
            }
            let indent = " ".repeat(prefix.depth * 4);
            let marker = match prefix.kind {
                ListKind::Bullet => format!("{indent}* "),
                ListKind::Numbered(number) => format!("{indent}{number}. "),
            };
            edits.push(Edit {
                range: range.clone(),
                replacement: marker,
            });

            let limit = self
                .prefixes
                .get(index + 1)
                .map_or(text.len(), |next| next.range.start);
            if let Some(tail) = text.get(range.end..limit) {
                self.continuations(&body, tail, range.end, &indent, &mut edits);
            }
        }
        edits
    }

    fn continuations(
        &self,
        body: &Body<'_>,
        tail: &str,
        start: usize,
        indent: &str,
        edits: &mut Vec<Edit>,
    ) {
        let mut marked = self.soft_breaks
            [self.soft_breaks.partition_point(|offset| *offset < start)..]
            .iter()
            .copied()
            .peekable();
        let mut newlines = tail
            .match_indices('\n')
            .map(|(offset, _)| start + offset)
            .peekable();
        while let Some(first) = newlines.next() {
            if marked.next() != Some(first) {
                break;
            }
            let newline_start = |offset: usize| {
                if offset > start && body.text.as_bytes()[offset - 1] == b'\r' {
                    offset - 1
                } else {
                    offset
                }
            };
            let mut end = first + 1;
            let mut count = 1;
            while let Some(&next) = newlines.peek()
                && newline_start(next) == end
                && marked.peek() == Some(&next)
            {
                newlines.next();
                marked.next();
                end = next + 1;
                count += 1;
            }
            let range = newline_start(first)..end;
            if end == start + tail.len() || body.overlaps_raw_markup(&range) {
                continue;
            }
            let breaks = &body.text[range.clone()];
            let hard_break = if count == 1 { "  " } else { "" };
            edits.push(Edit {
                range,
                replacement: format!("{hard_break}{breaks}{indent}\t"),
            });
        }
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
        rich_text::{CharacterFormat, FormatChange, StyleKind},
    };

    #[test]
    fn markdown_lists_convert_editor_marks_and_preserve_authored_lists() {
        let source = concat!(
            "Café\n\n• Root\nline two\n\nparagraph next\n",
            "    a. First TOKEN\n        • Nested\n    b. Second\n",
            "• Reset\n    a. Reset child\n• raw list\n\n",
            "- literal\n27. authored\n• authored lookalike",
        );
        let mut project = Project::new("Fixture");
        let raw_style = project.formatting.save_style(
            "Raw markup",
            StyleKind::Character,
            CharacterFormat::default(),
        );
        let mut rich = RichText::default();
        for (line, marker, depth, kind) in [
            ("• Root", "• ", 0, ListKind::Bullet),
            ("    a. First", "    a. ", 1, ListKind::Numbered(1)),
            ("        • Nested", "        • ", 2, ListKind::Bullet),
            ("    b. Second", "    b. ", 1, ListKind::Numbered(2)),
            ("• Reset", "• ", 0, ListKind::Bullet),
            ("    a. Reset child", "    a. ", 1, ListKind::Numbered(1)),
            ("• raw list", "• ", 0, ListKind::Bullet),
        ] {
            let start = source.find(line).unwrap();
            assert!(rich.set_list_prefix(
                source,
                ListPrefix {
                    range: start..start + marker.len(),
                    depth,
                    kind,
                    list: None,
                }
            ));
        }
        let single = source.find("\nline two").unwrap();
        let double = source.find("\n\nparagraph").unwrap();
        for offset in [single, double, double + 1] {
            assert!(rich.mark_soft_break(source, offset));
        }
        let styled_label = "First TOKEN";
        let label_start = source.find(styled_label).unwrap();
        let label = label_start..label_start + styled_label.len();
        assert!(rich.apply(source, label.clone(), FormatChange::Bold(true)));
        assert!(rich.set_link(
            source,
            label,
            ReferenceTarget::External("https://example.test".into())
        ));
        let raw_start = source.find("• raw list").unwrap();
        assert!(project.formatting.apply_style(
            raw_style,
            &mut rich,
            source,
            raw_start..raw_start + "• raw list".len()
        ));
        let item = &mut project.items[0].children[0];
        item.text = source.into();
        item.rich_text = Some(rich);

        let mut settings = CompileSettings {
            format: CompileFormat::Markdown,
            ..Default::default()
        };
        settings.markdown_project_metadata.0.clear();
        for (find, replace) in [("Café", "Préface UTF‑8"), ("TOKEN", "déjà")] {
            settings.replacements.push(Replacement {
                enabled: true,
                find: find.into(),
                replace: replace.into(),
                ..Default::default()
            });
        }
        let section = [CompileSection {
            item: &project.items[0].children[0],
            role: CompileSectionRole::MainText,
        }];
        let export = |settings: &CompileSettings| {
            settings
                .renderer(&project, &project.title)
                .render_sections(&section)[0]
                .to_string()
        };
        assert_eq!(
            export(&settings),
            concat!(
                "Préface UTF‑8\n\n• Root\nline two\n\nparagraph next\n",
                "    a. First déjà\n        • Nested\n    b. Second\n",
                "• Reset\n    a. Reset child\n• raw list\n\n",
                "- literal\n27. authored\n• authored lookalike",
            )
        );
        settings.markdown.convert_tables_and_lists = true;
        settings.save_new_format("Markdown Lists").unwrap();
        let mut restored: CompileSettings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        restored.markdown.convert_tables_and_lists = false;
        assert!(restored.apply_saved_format("Markdown Lists"));
        assert!(restored.markdown.convert_tables_and_lists);
        for syntax in [MarkdownSyntax::MultiMarkdown, MarkdownSyntax::Pandoc] {
            restored.markdown.syntax = syntax;
            assert_eq!(
                export(&restored),
                concat!(
                    "Préface UTF‑8\n\n* Root  \n\tline two\n\n\tparagraph next\n",
                    "    1. First déjà\n        * Nested\n    2. Second\n",
                    "* Reset\n    1. Reset child\n* raw list\n\n",
                    "- literal\n27. authored\n• authored lookalike",
                )
            );
        }
        restored.markdown.convert_tables_and_lists = false;
        restored.markdown.convert_rich_text = true;
        restored.markdown.escape_special_characters = false;
        restored.markdown.convert_links = true;
        restored.markdown.raw_markup_styles.insert(raw_style);
        assert_eq!(
            export(&restored),
            concat!(
                "Préface UTF‑8\n\n* Root  \n\tline two\n\n\tparagraph next\n",
                "    1. [**First déjà**](https://example.test)\n        * Nested\n    2. Second\n",
                "* Reset\n    1. Reset child\n• raw list\n\n",
                "- literal\n27. authored\n• authored lookalike",
            )
        );
    }
}
