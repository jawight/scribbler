use super::CompileSection;
use crate::rich_text::AnnotationKind;
use std::{collections::BTreeSet, fmt::Write as _};

pub(super) fn has_footnotes(items: &[CompileSection<'_>]) -> bool {
    items.iter().any(|section| {
        section
            .item
            .rich_text
            .iter()
            .flat_map(|rich| rich.annotations())
            .any(|note| {
                matches!(
                    note.kind,
                    AnnotationKind::Footnote | AnnotationKind::InlineFootnote
                )
            })
    })
}

#[derive(Default)]
pub(super) struct Footnotes<'a> {
    reserved: [BTreeSet<usize>; 2],
    notes: Vec<(&'static str, usize, &'a str)>,
    next: [usize; 2],
}

impl<'a> Footnotes<'a> {
    pub fn reserve(&mut self, source: &str) {
        for (position, _) in source.match_indices("[^") {
            let tail = &source[position + 2..];
            let Some(namespace) = [b"cf", b"fn"].iter().position(|prefix| {
                tail.as_bytes()
                    .get(..2)
                    .is_some_and(|value| value.eq_ignore_ascii_case(*prefix))
            }) else {
                continue;
            };
            let digits = tail[2..].bytes().take_while(u8::is_ascii_digit).count();
            if tail.as_bytes().get(digits + 2) == Some(&b']')
                && let Ok(number) = tail[2..digits + 2].parse()
            {
                self.reserved[namespace].insert(number);
            }
        }
    }

    pub fn reference(&mut self, body: &'a str, kind: AnnotationKind) -> String {
        let inline = kind == AnnotationKind::InlineFootnote;
        let namespace = usize::from(inline);
        let prefix = if inline { "fn" } else { "cf" };
        let next = &mut self.next[namespace];
        *next += 1;
        while self.reserved[namespace].contains(next) {
            *next += 1;
        }
        self.notes.push((prefix, *next, body));
        format!("[^{prefix}{next}]")
    }

    pub fn definitions(self) -> Option<String> {
        if self.notes.is_empty() {
            return None;
        }
        let mut output = String::new();
        for (prefix, id, body) in self.notes {
            if !output.is_empty() {
                output.push_str("\n\n");
            }
            let body = body.replace("\r\n", "\n").replace('\r', "\n");
            let mut lines = body.trim_matches('\n').split('\n');
            write!(
                output,
                "[^{prefix}{id}]: {}",
                lines.next().unwrap_or_default()
            )
            .expect("writing to a String succeeds");
            for line in lines {
                output.push('\n');
                if !line.is_empty() {
                    output.push_str("    ");
                    output.push_str(line);
                }
            }
        }
        Some(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        compile::{
            CompileFormat, CompileSectionRole, CompileSettings, MarkdownStyleRule, MarkdownSyntax,
            Replacement,
        },
        organization::ReferenceTarget,
        project::{Item, Kind, Project},
        rich_text::{CharacterFormat, FormatChange, ListKind, ListPrefix, RichText, StyleKind},
    };

    #[test]
    fn inline_footnotes_replace_the_marked_text_in_both_markdown_syntaxes() {
        let mut project = Project::new("Fixture");
        let item = &mut project.items[0].children[0];
        item.text = "Before café  \r\n Second line! Linked. Authored[^FN1].".into();
        let span = |needle: &str| {
            let start = item.text.find(needle).unwrap();
            start..start + needle.len()
        };
        let mut rich = RichText::default();
        for note in [" café  \r\n Second line", "!"] {
            rich.add_annotation(&item.text, span(note), AnnotationKind::InlineFootnote, "")
                .unwrap();
        }
        rich.add_annotation(
            &item.text,
            span("Linked"),
            AnnotationKind::Footnote,
            "Other note.",
        )
        .unwrap();
        item.rich_text = Some(rich);
        let mut second = Item::new("Second", Kind::Text);
        second.text = "Final note.".into();
        let mut rich = RichText::default();
        rich.add_annotation(
            &second.text,
            0..5,
            AnnotationKind::Footnote,
            "Linked again.",
        )
        .unwrap();
        rich.add_annotation(&second.text, 5..10, AnnotationKind::InlineFootnote, "")
            .unwrap();
        second.rich_text = Some(rich);
        project.items[0].children.push(second);
        let sections = project.items[0]
            .children
            .iter()
            .map(|item| CompileSection {
                item,
                role: CompileSectionRole::MainText,
            })
            .collect::<Vec<_>>();
        for syntax in [MarkdownSyntax::MultiMarkdown, MarkdownSyntax::Pandoc] {
            let mut settings = CompileSettings {
                format: CompileFormat::Markdown,
                ..Default::default()
            };
            settings.markdown_project_metadata.0.clear();
            settings.markdown.convert_rich_text = false;
            settings.markdown.convert_links = false;
            settings.markdown.convert_tables_and_lists = false;
            settings.markdown.syntax = syntax;
            let export = |settings: &CompileSettings| {
                settings
                    .renderer(&project, &project.title)
                    .render_sections(&sections)
                    .join("\n\n")
            };
            assert_eq!(
                export(&settings),
                concat!(
                    "Before[^fn2][^fn3] Linked[^cf1]. Authored[^FN1].\n\nFinal[^cf2][^fn4].\n\n",
                    "[^fn2]: café  \n     Second line\n\n[^fn3]: !\n\n[^cf1]: Other note.\n\n",
                    "[^cf2]: Linked again.\n\n[^fn4]: note",
                )
            );
            settings.omit_footnotes = true;
            assert_eq!(
                export(&settings),
                "Before Linked. Authored[^FN1].\n\nFinal."
            );
        }
    }

    #[test]
    fn markdown_linked_footnotes_keep_document_order_authored_ids_and_visible_text() {
        let mut project = Project::new("Fixture");
        let wrap = project.formatting.save_style(
            "Wrapper",
            StyleKind::Character,
            CharacterFormat::default(),
        );
        let remove = project.formatting.save_style(
            "Removed",
            StyleKind::Character,
            CharacterFormat::default(),
        );
        let first = "Start TOKEN and linked term. Authored[^CF1].\n\n[^CF1]: Kept.";
        let span = |needle: &str| {
            let start = first.find(needle).unwrap();
            start..start + needle.len()
        };
        let mut rich = RichText::default();
        assert!(rich.apply(first, span("TOKEN"), FormatChange::Bold(true)));
        assert!(
            project
                .formatting
                .apply_style(wrap, &mut rich, first, span("linked term"))
        );
        assert!(rich.set_link(
            first,
            span("linked term"),
            ReferenceTarget::External("https://example.test".into())
        ));
        for (label, note) in [
            ("TOKEN", "Café first.\r\nLine two.\r\n\r\nParagraph."),
            ("linked", "Short anchor."),
            ("linked term", "First shared end."),
            ("term", "Second shared end."),
        ] {
            assert!(
                rich.add_annotation(first, span(label), AnnotationKind::Footnote, note)
                    .is_some()
            );
        }
        assert!(
            rich.add_annotation(
                first,
                span("Start"),
                AnnotationKind::Comment,
                "Invisible comment"
            )
            .is_some()
        );

        let item = &mut project.items[0].children[0];
        item.text = first.into();
        item.rich_text = Some(rich);
        let mut second = Item::new("Second", Kind::Text);
        second.text = "Remove secret. Last word.".into();
        let mut rich = RichText::default();
        let private = "Remove secret. ";
        assert!(
            project
                .formatting
                .apply_style(remove, &mut rich, &second.text, 0..private.len())
        );
        assert!(
            rich.add_annotation(
                &second.text,
                0.."Remove secret".len(),
                AnnotationKind::Footnote,
                "Removed note"
            )
            .is_some()
        );
        let end = second.text.len() - 1;
        assert!(
            rich.add_annotation(
                &second.text,
                end - "word".len()..end,
                AnnotationKind::Footnote,
                "Final note."
            )
            .is_some()
        );
        second.rich_text = Some(rich);
        project.items[0].children.push(second);

        let mut settings = CompileSettings {
            format: CompileFormat::Markdown,
            ..Default::default()
        };
        settings.markdown_project_metadata.0.clear();
        settings.markdown.style_rules.insert(
            remove,
            MarkdownStyleRule {
                remove: true,
                ..Default::default()
            },
        );
        settings.replacements.push(Replacement {
            enabled: true,
            find: "TOKEN".into(),
            replace: "Café".into(),
            ..Default::default()
        });
        let sections = project.items[0]
            .children
            .iter()
            .map(|item| CompileSection {
                item,
                role: CompileSectionRole::MainText,
            })
            .collect::<Vec<_>>();
        let export = |settings: &CompileSettings| {
            settings
                .renderer(&project, &project.title)
                .render_sections(&sections)
                .iter()
                .map(|part| part.as_ref())
                .collect::<Vec<_>>()
                .join("\n\n")
        };
        let definitions = concat!(
            "[^cf2]: Café first.\n    Line two.\n\n    Paragraph.\n\n",
            "[^cf3]: Short anchor.\n\n[^cf4]: First shared end.\n\n[^cf5]: Second shared end.\n\n",
            "[^cf6]: Final note.",
        );
        assert_eq!(
            export(&settings),
            format!(
                "Start Café[^cf2] and linked[^cf3] term[^cf4][^cf5]. Authored[^CF1].\n\n[^CF1]: Kept.\n\nLast word[^cf6].\n\n{definitions}"
            )
        );

        settings.markdown.convert_rich_text = true;
        settings.markdown.escape_special_characters = false;
        settings.markdown.convert_links = true;
        settings.markdown.style_rules.insert(
            wrap,
            MarkdownStyleRule {
                prefix: "<span>".into(),
                suffix: "</span>".into(),
                ..Default::default()
            },
        );
        for syntax in [MarkdownSyntax::MultiMarkdown, MarkdownSyntax::Pandoc] {
            settings.markdown.syntax = syntax;
            assert_eq!(
                export(&settings),
                format!(
                    "Start **Café**[^cf2] and <span>[linked term](https://example.test)</span>[^cf3][^cf4][^cf5]. Authored[^CF1].\n\n[^CF1]: Kept.\n\nLast word[^cf6].\n\n{definitions}"
                )
            );
        }
        settings.omit_footnotes = true;
        assert_eq!(
            export(&settings),
            "Start **Café** and <span>[linked term](https://example.test)</span>. Authored[^CF1].\n\n[^CF1]: Kept.\n\nLast word."
        );
    }

    #[test]
    fn markdown_linked_footnotes_work_in_literal_mode_and_skip_consumed_caption_anchors() {
        let source = "• First\r\nCaption";
        let anchor = source.find("Caption").unwrap();
        let mut project = Project::new("Fixture");
        let caption_style = project.formatting.save_style(
            "Caption",
            StyleKind::Paragraph,
            CharacterFormat::default(),
        );
        let mut rich = RichText::default();
        assert!(project.formatting.apply_style(
            caption_style,
            &mut rich,
            source,
            anchor..source.len()
        ));
        assert!(rich.set_list_prefix(
            source,
            ListPrefix {
                range: 0.."• ".len(),
                depth: 0,
                kind: ListKind::Bullet,
                list: None,
            }
        ));
        for (range, body) in [
            ("• ".len()..anchor, "List note."),
            (anchor..source.len(), "Caption note."),
        ] {
            assert!(
                rich.add_annotation(source, range, AnnotationKind::Footnote, body)
                    .is_some()
            );
        }
        let table = rich.insert_table_at(source, anchor, 1, 1).unwrap();
        assert!(rich.table_mut(table).unwrap().set_cell(0, 0, "Grid"));
        let item = &mut project.items[0].children[0];
        item.text = source.into();
        item.rich_text = Some(rich);

        let mut settings = CompileSettings {
            format: CompileFormat::Markdown,
            ..Default::default()
        };
        settings.markdown_project_metadata.0.clear();
        settings.markdown.table_caption_style = Some(caption_style);
        let sections = [CompileSection {
            item: &project.items[0].children[0],
            role: CompileSectionRole::MainText,
        }];
        let export = |settings: &CompileSettings| {
            settings
                .renderer(&project, &project.title)
                .render_sections(&sections)
                .iter()
                .map(|part| part.as_ref())
                .collect::<Vec<_>>()
                .join("\n\n")
        };
        assert_eq!(
            export(&settings),
            "• First[^cf1]\r\nCaption[^cf2]\n\n[^cf1]: List note.\n\n[^cf2]: Caption note."
        );
        settings.markdown.convert_tables_and_lists = true;
        assert_eq!(
            export(&settings),
            "* First[^cf1]\r\n\n| Grid |\n| :--- |\n[Caption]\n\n[^cf1]: List note."
        );
    }
}
