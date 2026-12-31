use super::{
    CompileRenderer, MarkdownSettings, MarkdownSyntax, markdown_lists::Edit,
    markdown_rich_text::markdown_punctuation, markdown_styles::Affix,
};
use crate::{
    project::Item,
    rich_text::{IMAGE_MARKER, RichText, Table, TableAlignment},
};
use std::{collections::BTreeSet, fmt::Write as _, ops::Range};
use uuid::Uuid;

pub(super) fn tables(item: &Item) -> impl Iterator<Item = &Table> {
    item.rich_text
        .iter()
        .flat_map(|rich| rich.tables())
        .filter(|table| table.is_valid())
}

pub(super) struct Placement<'a> {
    anchor: Option<usize>,
    tables: Vec<PlacedTable<'a>>,
}

struct PlacedTable<'a> {
    table: &'a Table,
    caption: Option<Range<usize>>,
    markup: String,
}

pub(super) fn placements<'a>(
    item: &'a Item,
    rich: &RichText,
    caption_style: Option<Uuid>,
) -> Vec<Placement<'a>> {
    let mut placements = Vec::<Placement>::new();
    let mut ordered = tables(item)
        .map(|table| {
            (
                table
                    .anchor()
                    .filter(|&offset| rich.is_table_boundary(&item.text, offset)),
                table,
            )
        })
        .collect::<Vec<_>>();
    ordered.sort_by_key(|(anchor, _)| anchor.unwrap_or(usize::MAX));
    for (anchor, table) in ordered {
        let placed = PlacedTable {
            table,
            caption: None,
            markup: String::new(),
        };
        if let Some(last) = placements.last_mut()
            && last.anchor == anchor
        {
            last.tables.push(placed);
        } else {
            placements.push(Placement {
                anchor,
                tables: vec![placed],
            });
        }
    }
    let Some(style) = caption_style else {
        return placements;
    };
    let mut consumed = BTreeSet::new();
    for placement in &mut placements {
        let Some(anchor) = placement.anchor else {
            continue;
        };
        let text = &item.text;
        let hard_break = |offset| {
            text.as_bytes().get(offset) == Some(&b'\n')
                && rich.soft_breaks().binary_search(&offset).is_err()
        };
        let starts_paragraph = anchor == 0 || hard_break(anchor - 1);
        let following_start = if starts_paragraph {
            anchor
        } else {
            anchor.saturating_add(1)
        };
        let following = text
            .get(following_start..)
            .and_then(|tail| {
                let end = tail
                    .match_indices('\n')
                    .map(|(offset, _)| following_start + offset)
                    .find(|&offset| hard_break(offset))
                    .map_or(text.len(), |offset| offset + 1);
                styled_caption(text, rich, style, following_start..end)
            })
            .filter(|range| consumed.insert(range.start));
        if placement.tables.len() > 1 || following.is_none() {
            let end = if starts_paragraph {
                anchor.saturating_sub(1)
            } else {
                anchor
            };
            let start = text[..end]
                .rmatch_indices('\n')
                .map(|(offset, _)| offset)
                .find(|&offset| hard_break(offset))
                .map_or(0, |offset| offset + 1);
            placement.tables[0].caption = styled_caption(text, rich, style, start..anchor)
                .filter(|range| consumed.insert(range.start));
        }
        if let Some(caption) = following {
            let last = placement
                .tables
                .last_mut()
                .expect("a placement contains tables");
            last.caption = Some(caption);
        }
    }
    placements
}

fn styled_caption(
    text: &str,
    rich: &RichText,
    style: Uuid,
    range: Range<usize>,
) -> Option<Range<usize>> {
    let paragraph = text.get(range.clone())?;
    let trimmed = paragraph.trim();
    if trimmed.is_empty() {
        return None;
    }
    let first = range.start + paragraph.len() - paragraph.trim_start().len();
    let end = first + trimmed.len();
    let mut cursor = first;
    let spans = rich.spans();
    let initial = spans.partition_point(|span| span.range.end <= first);
    for span in spans[initial..]
        .iter()
        .take_while(|span| span.range.start < end)
    {
        let start = span.range.start.max(cursor);
        let finish = span.range.end.min(end);
        if start >= finish {
            continue;
        }
        if !text.get(cursor..start)?.trim().is_empty()
            || (span.format.named_style != Some(style)
                && !text.get(start..finish)?.trim().is_empty())
        {
            return None;
        }
        cursor = finish;
    }
    text.get(cursor..end)?.trim().is_empty().then_some(range)
}

impl Placement<'_> {
    pub fn consumes_affix(&self, affix: &Affix) -> bool {
        self.tables
            .iter()
            .filter_map(|table| table.caption.as_ref())
            .any(|caption| {
                if affix.opening {
                    (caption.start..caption.end).contains(&affix.position)
                } else {
                    caption.start < affix.position && affix.position <= caption.end
                }
            })
    }

    pub fn position(&self) -> usize {
        self.anchor.unwrap_or(usize::MAX)
    }

    pub fn remap(&mut self, edit: &Range<usize>, new_len: usize) {
        let shift = |offset: usize| {
            if offset <= edit.start {
                offset
            } else if offset >= edit.end {
                offset - edit.len() + new_len
            } else {
                edit.start
            }
        };
        self.anchor = self.anchor.map(shift);
        for table in &mut self.tables {
            if let Some(range) = &table.caption {
                if (edit.start < range.start && range.start < edit.end)
                    || (edit.start < range.end && range.end < edit.end)
                {
                    table.caption = None;
                } else {
                    table.caption = Some(shift(range.start)..shift(range.end));
                }
            }
        }
    }

    pub fn write(&mut self, renderer: &mut CompileRenderer<'_>, item: &Item) {
        for table in &mut self.tables {
            table.markup = if renderer.settings.format == super::CompileFormat::WebPage {
                super::rich_html::table(renderer, item, table.table)
            } else {
                renderer.markdown_table(item, table.table)
            };
        }
    }
}

pub(super) fn output_edits(
    placements: Vec<Placement<'_>>,
    text: &str,
    settings: &MarkdownSettings,
) -> Vec<Edit> {
    let mut edits = Vec::<Edit>::new();
    for placement in placements {
        let mut anchor = placement.anchor.unwrap_or(text.len());
        if anchor > 0 && text.as_bytes().get(anchor - 1..anchor + 1) == Some(b"\r\n") {
            anchor -= 1;
        } else if anchor != 0
            && anchor != text.len()
            && text.as_bytes()[anchor - 1] != b'\n'
            && text.as_bytes()[anchor] != b'\n'
        {
            anchor = text[..anchor].rfind('\n').map_or(0, |offset| offset + 1);
        }
        let mut range = anchor..anchor;
        let mut output = String::new();
        for table in placement.tables {
            let mut markup = table.markup;
            if let Some(caption) = table.caption
                && (caption.end >= anchor || text[caption.end..anchor].trim().is_empty())
                && (caption.start <= anchor || text[anchor..caption.start].trim().is_empty())
            {
                let body = text[caption.clone()].trim();
                // Keep an image-bearing paragraph in the body so its anchor
                // can be rendered by the inline Markdown writer.
                if !body.is_empty() && !body.contains(IMAGE_MARKER) {
                    write_caption(&mut markup, body, settings);
                    range.start = range.start.min(caption.start);
                    range.end = range.end.max(caption.end);
                }
            }
            if !output.is_empty() {
                output.push_str("\n\n");
            }
            output.push_str(&markup);
        }
        if let Some(last) = edits.last_mut()
            && last.range.end > range.start
        {
            last.range.start = last.range.start.min(range.start);
            last.range.end = last.range.end.max(range.end);
            last.replacement.push_str("\n\n");
            last.replacement.push_str(&output);
        } else {
            edits.push(Edit {
                range,
                replacement: output,
            });
        }
    }
    edits
}

fn write_caption(table: &mut String, text: &str, settings: &MarkdownSettings) {
    if settings.syntax == MarkdownSyntax::Pandoc && table.starts_with("<table>\n") {
        let mut caption = "<caption>".to_owned();
        write_cell(&mut caption, text, write_html_char);
        caption.push_str("</caption>\n");
        table.insert_str("<table>\n".len(), &caption);
        return;
    }
    let mmd = settings.syntax == MarkdownSyntax::MultiMarkdown;
    table.push_str(if mmd { "\n[" } else { "\n\nTable: " });
    write_cell(table, text, |output, ch| {
        if (mmd && matches!(ch, '\\' | '[' | ']'))
            || (settings.convert_rich_text
                && settings.escape_special_characters
                && markdown_punctuation(ch))
        {
            output.push('\\');
        }
        output.push(ch);
    });
    if mmd {
        table.push(']');
    }
}

impl CompileRenderer<'_> {
    fn markdown_table(&mut self, item: &Item, table: &Table) -> String {
        let markdown = &self.markdown;
        let mut output = String::new();
        if table.horizontal_merges().iter().any(|span| span.height > 1)
            || (markdown.syntax == MarkdownSyntax::Pandoc && !table.horizontal_merges().is_empty())
        {
            self.write_html_table(&mut output, item, table);
        } else {
            let escape = markdown.convert_rich_text && markdown.escape_special_characters;
            self.write_pipe_table(&mut output, item, table, escape);
        }
        output
    }

    fn write_pipe_table(&mut self, output: &mut String, item: &Item, table: &Table, escape: bool) {
        for row in 0..table.row_count() {
            if row > 0 {
                output.push('\n');
            }
            output.push('|');
            for (_, span, cell) in visible_cells(table, row) {
                output.push(' ');
                write_cell(output, &self.render(item, cell), |output, ch| {
                    if matches!(ch, '\\' | '|') || (escape && markdown_punctuation(ch)) {
                        output.push('\\');
                    }
                    output.push(ch);
                });
                output.push(' ');
                output.extend(std::iter::repeat_n('|', span));
            }
            if row == 0 {
                output.push_str("\n|");
                for column in 0..table.column_count() {
                    output.push_str(match table.column_alignment(column) {
                        TableAlignment::Left => " :--- |",
                        TableAlignment::Center => " :---: |",
                        TableAlignment::Right => " ---: |",
                    });
                }
            }
        }
    }

    // Pandoc's pipe-table syntax cannot represent a colspan. Raw HTML preserves
    // cell boundaries without measuring the display width of Unicode cell contents.
    fn write_html_table(&mut self, output: &mut String, item: &Item, table: &Table) {
        let crosses_header = table
            .horizontal_merges()
            .iter()
            .any(|span| span.row == 0 && span.height > 1);
        output.push_str(if crosses_header {
            "<table>\n<tbody>\n"
        } else {
            "<table>\n<thead>\n"
        });
        for row in 0..table.row_count() {
            if row == 1 && !crosses_header {
                output.push_str("</thead>\n<tbody>\n");
            }
            let tag = if row == 0 { "th" } else { "td" };
            output.push_str("<tr>\n");
            for (column, span, cell) in visible_cells(table, row) {
                let align = match table.column_alignment(column) {
                    TableAlignment::Left => "left",
                    TableAlignment::Center => "center",
                    TableAlignment::Right => "right",
                };
                write!(output, "<{tag}").expect("writing to a String succeeds");
                if span > 1 {
                    write!(output, " colspan=\"{span}\"").expect("writing to a String succeeds");
                }
                if let Some(cell_span) = table.cell_span(row, column).filter(|cell| cell.height > 1)
                {
                    let height = cell_span.height;
                    write!(output, " rowspan=\"{height}\"").expect("writing to a String succeeds");
                }
                write!(output, " style=\"text-align: {align};\">")
                    .expect("writing to a String succeeds");
                write_cell(output, &self.render(item, cell), write_html_char);
                writeln!(output, "</{tag}>").expect("writing to a String succeeds");
            }
            output.push_str("</tr>\n");
        }
        if table.row_count() == 1 {
            output.push_str("</thead>\n");
        } else {
            output.push_str("</tbody>\n");
        }
        output.push_str("</table>");
    }
}

fn write_html_char(output: &mut String, ch: char) {
    match ch {
        '&' => output.push_str("&amp;"),
        '<' => output.push_str("&lt;"),
        '>' => output.push_str("&gt;"),
        '"' => output.push_str("&quot;"),
        '\'' => output.push_str("&#39;"),
        _ => output.push(ch),
    }
}

pub(super) fn visible_cells(
    table: &Table,
    row: usize,
) -> impl Iterator<Item = (usize, usize, &str)> {
    table.rows()[row]
        .iter()
        .enumerate()
        .filter_map(move |(column, cell)| {
            let span = table.horizontal_merge_width(row, column);
            (span > 0).then_some((column, span, cell.as_str()))
        })
}

fn write_cell(output: &mut String, text: &str, mut write_char: impl FnMut(&mut String, char)) {
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if matches!(ch, '\r' | '\n') {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            output.push_str("<br>");
        } else {
            write_char(output, ch);
        }
    }
}

pub(super) fn write_block(output: &mut String, table: &str, following: &str) {
    let before_break = output
        .strip_suffix("\r\n")
        .or_else(|| output.strip_suffix(['\r', '\n']));
    match before_break {
        None if !output.is_empty() => output.push_str("\n\n"),
        None => {}
        Some(before) if before.ends_with(['\r', '\n']) => {}
        Some(_) if output.ends_with('\r') => output.push('\r'),
        Some(_) => output.push('\n'),
    }
    output.push_str(table);
    if !following.is_empty() {
        let after_break = following
            .strip_prefix("\r\n")
            .or_else(|| following.strip_prefix(['\r', '\n']));
        match after_break {
            None => output.push_str("\n\n"),
            Some(after) if after.starts_with(['\r', '\n']) => {}
            Some(_) => output.push('\n'),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        compile::{CompileFormat, CompileSection, CompileSectionRole, CompileSettings},
        project::Project,
        rich_text::{CharacterFormat, FormatChange, RichText, StyleKind},
    };

    #[test]
    fn merged_tables_emit_multimarkdown_spans_and_safe_pandoc_html() {
        let mut project = Project::new("Fixture");
        let item = &mut project.items[0].children[0];
        item.text = "Body".into();
        let mut rich = RichText::default();
        let id = rich.insert_table(3, 3).unwrap();
        let table = rich.table_mut(id).unwrap();
        for (row, column, text) in [
            (0, 0, "Café | π"),
            (0, 2, "Last"),
            (1, 0, "First"),
            (1, 1, "Multiline\r\n子"),
            (2, 0, "Left"),
            (2, 1, "Center"),
            (2, 2, "Right"),
        ] {
            assert!(table.set_cell(row, column, text));
        }
        assert!(table.set_column_alignment(1, TableAlignment::Center));
        assert!(table.set_column_alignment(2, TableAlignment::Right));
        assert!(table.merge_horizontal(0, 0, 2));
        assert!(table.merge_horizontal(1, 1, 2));
        let unmerged = rich.insert_table(1, 1).unwrap();
        assert!(rich.table_mut(unmerged).unwrap().set_cell(0, 0, "Plain"));
        item.rich_text = Some(rich);

        let mut settings = CompileSettings {
            format: CompileFormat::Markdown,
            ..Default::default()
        };
        settings.markdown_project_metadata.0.clear();
        settings.markdown.convert_tables_and_lists = true;
        let export = |settings: &CompileSettings, project: &Project| {
            settings
                .renderer(project, &project.title)
                .render_sections(&[CompileSection {
                    item: &project.items[0].children[0],
                    role: CompileSectionRole::MainText,
                }])[0]
                .to_string()
        };
        assert_eq!(
            export(&settings, &project),
            concat!(
                "Body\n\n| Café \\| π || Last |\n| :--- | :---: | ---: |\n",
                "| First | Multiline<br>子 ||\n| Left | Center | Right |\n\n",
                "| Plain |\n| :--- |"
            )
        );

        assert!(
            project.items[0].children[0]
                .rich_text
                .as_mut()
                .unwrap()
                .table_mut(id)
                .unwrap()
                .set_cell(1, 1, "</table><img src=x> & \"quote\"'\r\n子")
        );
        settings.markdown.syntax = MarkdownSyntax::Pandoc;
        assert_eq!(
            export(&settings, &project),
            concat!(
                "Body\n\n<table>\n<thead>\n<tr>\n",
                "<th colspan=\"2\" style=\"text-align: left;\">Café | π</th>\n",
                "<th style=\"text-align: right;\">Last</th>\n",
                "</tr>\n</thead>\n<tbody>\n<tr>\n",
                "<td style=\"text-align: left;\">First</td>\n",
                "<td colspan=\"2\" style=\"text-align: center;\">&lt;/table&gt;&lt;img src=x&gt; &amp; &quot;quote&quot;&#39;<br>子</td>\n",
                "</tr>\n<tr>\n",
                "<td style=\"text-align: left;\">Left</td>\n",
                "<td style=\"text-align: center;\">Center</td>\n",
                "<td style=\"text-align: right;\">Right</td>\n",
                "</tr>\n</tbody>\n</table>\n\n| Plain |\n| :--- |"
            )
        );
    }

    #[test]
    fn anchored_tables_consume_adjacent_styled_paragraphs_once_and_keep_source_order() {
        use crate::compile::Replacement;

        let source = concat!(
            "Préface <$n>.\n\nBefore caption.\nAfter caption <$n>.\nThen prose <$n>.\n\n",
            "Far caption.\n\nUntouched.\nMixed caption prose.\nAfter mixed.",
        );
        let mut project = Project::new("Fixture");
        let style = project.formatting.save_style(
            "Table caption",
            StyleKind::Paragraph,
            CharacterFormat::default(),
        );
        let mut rich = RichText::default();
        for paragraph in [
            "Before caption.",
            "After caption <$n>.",
            "Far caption.",
            "Mixed caption prose.",
        ] {
            let start = source.find(paragraph).unwrap();
            assert!(project.formatting.apply_style(
                style,
                &mut rich,
                source,
                start..start + paragraph.len()
            ));
        }
        let unstyled = source.find("prose.\nAfter mixed").unwrap();
        assert!(rich.apply(
            source,
            unstyled..unstyled + "prose.".len(),
            FormatChange::Clear
        ));

        let anchor = source.find("After caption").unwrap();
        let first = rich.insert_table_at(source, anchor, 1, 1).unwrap();
        assert!(rich.table_mut(first).unwrap().set_cell(0, 0, "First <$n>"));
        let next = rich.insert_table_at(source, anchor, 1, 2).unwrap();
        let table = rich.table_mut(next).unwrap();
        assert!(table.set_cell(0, 0, "Merged <$n>"));
        assert!(table.merge_horizontal(0, 0, 2));
        for (paragraph, contents) in [("Untouched.", "Third"), ("Mixed caption prose.", "Fourth")] {
            let table = rich
                .insert_table_at(source, source.find(paragraph).unwrap(), 1, 1)
                .unwrap();
            assert!(rich.table_mut(table).unwrap().set_cell(0, 0, contents));
        }
        let item = &mut project.items[0].children[0];
        item.text = source.into();
        item.rich_text = Some(rich);

        let mut settings = CompileSettings {
            format: CompileFormat::Markdown,
            ..Default::default()
        };
        settings.markdown_project_metadata.0.clear();
        settings.replacements.push(Replacement {
            enabled: true,
            find: "Préface".into(),
            replace: "Début du texte".into(),
            ..Default::default()
        });
        let export = |settings: &CompileSettings| {
            settings
                .renderer(&project, &project.title)
                .render_sections(&[CompileSection {
                    item: &project.items[0].children[0],
                    role: CompileSectionRole::MainText,
                }])[0]
                .to_string()
        };

        settings.markdown.table_caption_style = Some(style);
        assert_eq!(
            export(&settings),
            concat!(
                "Début du texte 1.\n\nBefore caption.\nAfter caption 2.\nThen prose 3.\n\n",
                "Far caption.\n\nUntouched.\nMixed caption prose.\nAfter mixed.",
            )
        );

        settings.markdown.convert_tables_and_lists = true;
        settings.save_new_format("Tables with captions").unwrap();
        let mut restored: CompileSettings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        restored.markdown.table_caption_style = None;
        assert!(export(&restored).contains(
            "Before caption.\n\n| First 2 |\n| :--- |\n\n| Merged 3 ||\n| :--- | :--- |\n\nAfter caption 4."
        ));
        assert!(restored.apply_saved_format("Tables with captions"));
        assert_eq!(restored.markdown.table_caption_style, Some(style));
        assert_eq!(
            export(&restored),
            concat!(
                "Début du texte 1.\n\n| First 2 |\n| :--- |\n[Before caption.]\n\n",
                "| Merged 3 ||\n| :--- | :--- |\n[After caption 4.]\n\nThen prose 5.\n\n",
                "Far caption.\n\n| Third |\n| :--- |\n\nUntouched.\n\n",
                "| Fourth |\n| :--- |\n\nMixed caption prose.\nAfter mixed.",
            )
        );
        restored.markdown.syntax = MarkdownSyntax::Pandoc;
        assert_eq!(
            export(&restored),
            concat!(
                "Début du texte 1.\n\n| First 2 |\n| :--- |\n\nTable: Before caption.\n\n",
                "<table>\n<caption>After caption 4.</caption>\n<thead>\n<tr>\n",
                "<th colspan=\"2\" style=\"text-align: left;\">Merged 3</th>\n</tr>\n</thead>\n</table>\n\n",
                "Then prose 5.\n\nFar caption.\n\n| Third |\n| :--- |\n\nUntouched.\n\n",
                "| Fourth |\n| :--- |\n\nMixed caption prose.\nAfter mixed.",
            )
        );
    }
}
