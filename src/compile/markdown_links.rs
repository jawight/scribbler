use super::{
    BodyLink, CommentOutput, CompileRenderer, CompileSection, CompileSettings, FormatSpan,
    MarkdownSyntax, OutputAnnotation, ReferenceTarget, RunInHeading, assemble_section,
    item_in_subtree, markdown_footnotes::Footnotes, markdown_lists::Edit, markdown_rich_text::Body,
    markdown_styles::Affix, markdown_tables::write_block,
};
use crate::{
    project::Kind,
    rich_text::{IMAGE_MARKER, InlineImage},
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
};
use uuid::Uuid;

struct Destination {
    label: String,
    explicit: bool,
    heading: bool,
}

impl CompileRenderer<'_> {
    pub(super) fn render_markdown_sections<'a>(
        &mut self,
        items: &[CompileSection<'a>],
        header: Option<&str>,
        named_notes: &super::NamedFootnotes<'a>,
        images: &mut Vec<(String, &'a InlineImage)>,
    ) -> Vec<Cow<'a, str>> {
        let mut first = self.settings.format == super::CompileFormat::Markdown;
        let sections = items
            .iter()
            .map(|section| {
                let item = section.item;
                let layout = self.settings.layout(self.project, item);
                let mut parts = self.render_parts(item, layout, named_notes, Some(first));
                first &= !parts.has_word_content();
                self.number_markdown_title(item, layout, &mut parts.title);
                let navigation_title = parts.title.clone();
                parts.run_in = RunInHeading::split(
                    parts.run_in_target,
                    &mut parts.title,
                    &mut parts.title_small_caps,
                );
                let level = parts.title.as_ref().map_or(0, |_| {
                    self.markdown
                        .effective_heading_level(self.project, item, layout)
                });
                (item, parts, level, navigation_title)
            })
            .collect::<Vec<_>>();
        let markdown = &self.markdown;
        let mut footnotes = Footnotes::default();
        let mut comments = CommentOutput::default();
        if sections
            .iter()
            .any(|(_, parts, _, _)| !parts.annotations.is_empty())
        {
            if let Some(header) = header {
                footnotes.reserve(header);
            }
            for (_, parts, _, _) in &sections {
                for text in [&parts.title, &parts.text, &parts.synopsis, &parts.notes]
                    .into_iter()
                    .flatten()
                {
                    footnotes.reserve(text);
                }
                for table in &parts.tables {
                    footnotes.reserve(&table.replacement);
                }
                for affix in &parts.affixes {
                    footnotes.reserve(&affix.text);
                }
                for note in &parts.annotations {
                    footnotes.reserve(note.body);
                }
            }
        }
        let referenced = sections
            .iter()
            .flat_map(|(_, parts, _, _)| {
                parts.links.iter().filter(|link| {
                    parts
                        .text
                        .as_deref()
                        .and_then(|text| {
                            let body = Body {
                                text,
                                formats: &parts.formats,
                                escape: false,
                            };
                            link_label(&body, link, &parts.list_edits, &parts.tables)
                        })
                        .is_some()
                })
            })
            .filter_map(|link| match link.target {
                ReferenceTarget::Item(id) => Some(id),
                ReferenceTarget::External(_) => None,
            })
            .collect::<BTreeSet<_>>();
        let mut title_counts = BTreeMap::new();
        for (_, _, _, navigation_title) in &sections {
            if let Some(title) = navigation_title {
                *title_counts.entry(reference_key(title)).or_insert(0) += 1;
            }
        }
        let draft = self
            .project
            .items
            .iter()
            .find(|item| item.kind == Kind::Draft);
        let destinations = sections
            .iter()
            .filter_map(|(item, _, level, navigation_title)| {
                let title = navigation_title.as_deref()?.trim();
                if title.is_empty()
                    || !referenced.contains(&item.id)
                    || item_in_subtree(draft?, item.id).is_none()
                {
                    return None;
                }
                let heading = *level > 0;
                let explicit = markdown.syntax == MarkdownSyntax::Pandoc
                    || !heading
                    || title_counts[&reference_key(title)] > 1
                    || !title
                        .chars()
                        .all(|ch| ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_'));
                let label = if explicit {
                    let mut label = format!("section-{}", item.id.simple());
                    while title_counts.contains_key(&reference_key(&label)) {
                        label.push_str("-ref");
                    }
                    label
                } else {
                    title.to_owned()
                };
                Some((
                    item.id,
                    Destination {
                        label,
                        explicit,
                        heading,
                    },
                ))
            })
            .collect::<BTreeMap<_, _>>();

        let latex = self.settings.format.is_multimarkdown_latex();
        let preset = self.settings.preset();
        let mut has_previous_section = false;
        let mut rendered = sections
            .into_iter()
            .map(|(item, mut parts, level, _)| {
                if parts.title.is_none()
                    && let Some(run_in) = &mut parts.run_in
                    && let Some(target) =
                        destinations.get(&item.id).filter(|target| target.explicit)
                {
                    run_in.line = match markdown.syntax {
                        MarkdownSyntax::MultiMarkdown => {
                            format!("<a id=\"{}\"></a>{}", target.label, run_in.line)
                        }
                        MarkdownSyntax::Pandoc => {
                            format!("[{}]{{#{}}}", escape_label(&run_in.line), target.label)
                        }
                    };
                }
                let title = parts.title.map(|title| {
                    let explicit = destinations.get(&item.id).filter(|target| target.explicit);
                    if markdown.syntax == MarkdownSyntax::Pandoc
                        && let Some(target) = explicit.filter(|target| target.heading)
                    {
                        let heading = markdown.format_heading(level, &title);
                        return Cow::Owned(format!("{heading} {{#{}}}", target.label));
                    }
                    let title = match explicit {
                        Some(target) => Cow::Owned(match (markdown.syntax, target.heading) {
                            (MarkdownSyntax::MultiMarkdown, true) => {
                                format!("{title} [{}]", target.label)
                            }
                            (MarkdownSyntax::MultiMarkdown, false) => {
                                format!("<a id=\"{}\"></a>{title}", target.label)
                            }
                            (MarkdownSyntax::Pandoc, _) => {
                                format!("[{}]{{#{}}}", escape_label(&title), target.label)
                            }
                        }),
                        None => title,
                    };
                    if level > 0 && !title.is_empty() {
                        Cow::Owned(markdown.format_heading(level, &title))
                    } else {
                        title
                    }
                });
                let text = parts.text.map(|text| {
                    write_body(
                        text,
                        BodyEdits {
                            links: &parts.links,
                            formats: &parts.formats,
                            lists: parts.list_edits,
                            tables: parts.tables,
                            affixes: parts.affixes,
                            notes: parts.annotations,
                            images: parts.images,
                            settings: self.settings,
                            author: &self.author.full_name,
                        },
                        &destinations,
                        &mut footnotes,
                        &mut comments,
                        images,
                    )
                });
                let section = assemble_section(
                    title,
                    text,
                    parts.synopsis,
                    parts.notes,
                    self.settings.notes_after_text,
                    parts.run_in.as_ref(),
                );
                if !latex || section.trim().is_empty() {
                    return section;
                }
                let previous = std::mem::replace(&mut has_previous_section, true);
                let layout = self.settings.layout(self.project, item);
                let separator = match (layout, preset) {
                    (super::SectionLayout::TextOnNewPage, _) => "\\clearpage",
                    (_, super::CompilePreset::LatexManuscriptCourier) => "\\par\\medskip",
                    (
                        _,
                        super::CompilePreset::LatexBookMemoir
                        | super::CompilePreset::LatexBookTufte,
                    ) if level == 0 => "\\par\\bigskip",
                    _ => return section,
                };
                if previous {
                    Cow::Owned(format!("```{{=latex}}\n{separator}\n```\n\n{section}"))
                } else {
                    section
                }
            })
            .collect::<Vec<_>>();
        if let Some(definitions) = footnotes.definitions() {
            rendered.push(Cow::Owned(definitions));
        }
        rendered
    }
}

fn reference_key(title: &str) -> String {
    title
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

struct BodyEdits<'a, 'settings> {
    links: &'settings [BodyLink],
    formats: &'settings [FormatSpan],
    lists: Vec<Edit>,
    tables: Vec<Edit>,
    affixes: Vec<Affix>,
    notes: Vec<OutputAnnotation<'a>>,
    images: Vec<(usize, &'a InlineImage)>,
    settings: &'settings CompileSettings,
    author: &'settings str,
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum EditOrder {
    StyleSuffix,
    Footnote,
    Table,
    StylePrefix,
    Inline,
}

fn write_body<'a>(
    text: Cow<'a, str>,
    BodyEdits {
        links,
        formats,
        lists: mut list_edits,
        tables,
        mut affixes,
        notes,
        images,
        settings,
        author,
    }: BodyEdits<'a, '_>,
    destinations: &BTreeMap<Uuid, Destination>,
    footnotes: &mut Footnotes<'a>,
    comments: &mut CommentOutput,
    assets: &mut Vec<(String, &'a InlineImage)>,
) -> Cow<'a, str> {
    let markdown = &settings.markdown;
    let syntax = settings.fixed_markdown_syntax().unwrap_or(markdown.syntax);
    let body = Body {
        text: &text,
        formats,
        escape: markdown.convert_rich_text && markdown.escape_special_characters,
    };
    let mut image_edits = Vec::<Edit>::new();
    for (offset, image) in images {
        let range = offset..offset + IMAGE_MARKER.len_utf8();
        if image_edits.last().is_some_and(|last| last.range == range) {
            continue;
        }
        let name = format!("scribbler-image-{}-{}", image.id.simple(), assets.len());
        let alt = escape_label(&image.name.replace(['\r', '\n'], " ").replace('&', "&amp;"));
        image_edits.push(Edit {
            range,
            replacement: format!("![{alt}]({name})"),
        });
        assets.push((name, image));
    }
    list_edits.retain(|edit| !overlaps(&image_edits, &edit.range));
    let mut link_edits = Vec::new();
    affixes.sort_by_key(|affix| (affix.position, affix.opening));
    for link in links {
        let Some((start, label)) = link_label(&body, link, &list_edits, &tables) else {
            continue;
        };
        let range = start..start + label.len();
        let inner = affixes.partition_point(|affix| affix.position <= start)
            ..affixes.partition_point(|affix| affix.position < range.end);
        let link_images = &image_edits[image_edits.partition_point(|edit| edit.range.end <= start)
            ..image_edits.partition_point(|edit| edit.range.start < range.end)];
        let formatted = body.has_format(&range) || !inner.is_empty() || !link_images.is_empty();
        let escape = || {
            let mut escaped = String::new();
            let mut cursor = start;
            let literal = |out: &mut String, range: std::ops::Range<usize>| {
                if markdown.convert_rich_text {
                    body.write(out, range, true);
                } else {
                    out.push_str(&escape_label(&text[range]));
                }
            };
            let mut affixes = affixes[inner.clone()].iter().peekable();
            for image in link_images {
                while let Some(affix) = affixes.next_if(|affix| affix.position <= image.range.start)
                {
                    literal(&mut escaped, cursor..affix.position);
                    escaped.push_str(&affix.text);
                    cursor = affix.position;
                }
                literal(&mut escaped, cursor..image.range.start);
                escaped.push_str(&image.replacement);
                cursor = image.range.end;
            }
            for affix in affixes {
                literal(&mut escaped, cursor..affix.position);
                escaped.push_str(&affix.text);
                cursor = affix.position;
            }
            literal(&mut escaped, cursor..range.end);
            escaped
        };
        let markup = match &link.target {
            ReferenceTarget::External(url) if link.target.validate().is_ok() => {
                if syntax == MarkdownSyntax::MultiMarkdown
                    && !formatted
                    && label == url
                    && !url.contains(['<', '>'])
                {
                    format!("<{url}>")
                } else {
                    format!("[{}]({})", escape(), escape_url(url))
                }
            }
            ReferenceTarget::Item(id) => {
                let Some(target) = destinations.get(id) else {
                    continue;
                };
                let text = escape();
                match syntax {
                    MarkdownSyntax::MultiMarkdown if target.heading => {
                        let reference = if !formatted && label == target.label {
                            ""
                        } else {
                            &target.label
                        };
                        format!("[{text}][{reference}]")
                    }
                    _ => format!("[{text}](#{})", target.label),
                }
            }
            ReferenceTarget::External(_) => continue,
        };
        link_edits.push(Edit {
            range,
            replacement: markup,
        });
    }
    if !image_edits.is_empty() {
        image_edits.retain(|image| !overlaps(&link_edits, &image.range));
        link_edits.extend(image_edits);
        link_edits.sort_by_key(|edit| (edit.range.start, edit.range.end));
    }
    if let Some(template) = &settings.comment_template {
        let comment_edits = comments.edits(&text, &notes, template, author, |range| {
            tables
                .iter()
                .chain(&list_edits)
                .chain(&link_edits)
                .filter(|edit| edit.range.start < range.end && range.start < edit.range.end)
                .map(|edit| edit.range.end)
                .max()
                .unwrap_or(range.start)
        });
        link_edits.extend(comment_edits);
        link_edits.sort_by_key(|edit| (edit.range.start, edit.range.end));
    }
    let mut notes = notes
        .iter()
        .filter(|note| note.kind != crate::rich_text::AnnotationKind::Comment)
        .filter_map(|note| {
            note_position(note, &body, &tables, &list_edits, &link_edits)
                .map(|position| (position, note))
        })
        .collect::<Vec<_>>();
    notes.sort_by_key(|&(position, _)| position);
    let note_edits = notes
        .into_iter()
        .map(|(position, note)| {
            let replacement = if note.kind == crate::rich_text::AnnotationKind::InlineAnnotation {
                let mut markup = String::new();
                if let Some(html) = &note.html {
                    html.write(&mut markup, note.body);
                } else {
                    settings.write_inline_annotation(&mut markup, note.body);
                }
                markup
            } else {
                footnotes.reference(note.body, note.kind)
            };
            Edit {
                range: position..position,
                replacement,
            }
        })
        .collect::<Vec<_>>();
    if tables.is_empty()
        && list_edits.is_empty()
        && link_edits.is_empty()
        && affixes.is_empty()
        && note_edits.is_empty()
        && formats.is_empty()
        && !body.escape
    {
        text
    } else {
        list_edits.retain(|edit| !overlaps(&tables, &edit.range));
        let mut edits = tables
            .iter()
            .map(|table| {
                (
                    table.range.clone(),
                    table.replacement.as_str(),
                    EditOrder::Table,
                )
            })
            .collect::<Vec<_>>();
        edits.extend(list_edits.iter().chain(&link_edits).map(|edit| {
            (
                edit.range.clone(),
                edit.replacement.as_str(),
                EditOrder::Inline,
            )
        }));
        edits.extend(note_edits.iter().map(|edit| {
            (
                edit.range.clone(),
                edit.replacement.as_str(),
                EditOrder::Footnote,
            )
        }));
        for affix in &affixes {
            let position = affix.position;
            let first_table = tables.partition_point(|table| table.range.end < position);
            if tables[first_table..]
                .iter()
                .take_while(|table| table.range.start <= position)
                .any(|table| {
                    !table.range.is_empty()
                        && if affix.opening {
                            position < table.range.end
                        } else {
                            position > table.range.start
                        }
                })
            {
                continue;
            }
            let first_link = link_edits.partition_point(|link| link.range.end <= position);
            if link_edits
                .get(first_link)
                .is_some_and(|link| link.range.start < position)
            {
                continue;
            }
            let first_list = list_edits.partition_point(|list| list.range.end <= position);
            let position = list_edits
                .get(first_list)
                .filter(|list| list.range.start < position)
                .map_or(position, |list| list.range.end);
            edits.push((
                position..position,
                affix.text.as_str(),
                if affix.opening {
                    EditOrder::StylePrefix
                } else {
                    EditOrder::StyleSuffix
                },
            ));
        }
        edits.sort_by_key(|(range, _, order)| (range.start, *order));
        let mut output = String::new();
        let mut cursor = 0;
        for (range, replacement, order) in edits {
            body.write(&mut output, cursor..range.start, false);
            if order == EditOrder::Table {
                write_block(&mut output, replacement, &text[range.end..]);
            } else {
                output.push_str(replacement);
            }
            cursor = range.end;
        }
        body.write(&mut output, cursor..text.len(), false);
        Cow::Owned(output)
    }
}

fn note_position(
    note: &OutputAnnotation<'_>,
    body: &Body<'_>,
    tables: &[Edit],
    lists: &[Edit],
    links: &[Edit],
) -> Option<usize> {
    if note.kind.is_inline() {
        let position = [tables, lists, links]
            .iter()
            .fold(note.end, |position, edits| {
                let first = edits.partition_point(|edit| edit.range.end <= position);
                edits
                    .get(first)
                    .filter(|edit| edit.range.start < position)
                    .map_or(position, |edit| edit.range.start)
            });
        return Some(position);
    }
    let start = note.anchor_start?;
    let label = body.text.get(start..note.end)?.trim_end();
    if label.is_empty() || note.body.trim().is_empty() {
        return None;
    }
    let mut position = start + label.len();
    let first_format = body
        .formats
        .partition_point(|span| span.range.end <= position);
    if let Some(raw) = body
        .formats
        .get(first_format)
        .filter(|span| span.range.start < position && span.format.named_style.is_some())
    {
        position = raw.range.end;
    }
    for edits in [lists, links] {
        let first = edits.partition_point(|edit| edit.range.end <= position);
        if let Some(edit) = edits.get(first).filter(|edit| edit.range.start < position) {
            position = edit.range.end;
        }
    }
    let first = tables.partition_point(|table| table.range.end < position);
    if let Some(table) = tables
        .get(first)
        .filter(|table| !table.range.is_empty() && table.range.start < position)
    {
        if start >= table.range.start {
            // The anchor was entirely consumed as a table caption.
            return None;
        }
        if position < table.range.end {
            position = table.range.start;
        }
    }
    Some(position)
}

fn link_label<'a>(
    body: &Body<'a>,
    link: &BodyLink,
    list_edits: &[Edit],
    tables: &[Edit],
) -> Option<(usize, &'a str)> {
    let anchor = body.text.get(link.range.clone())?;
    let label = anchor.trim();
    (!label.is_empty()
        && !label.contains(['\r', '\n'])
        && link.complete
        && !overlaps(list_edits, &link.range)
        && !overlaps(tables, &link.range)
        && !body.overlaps_raw_markup(&link.range))
    .then(|| {
        (
            link.range.start + anchor.len() - anchor.trim_start().len(),
            label,
        )
    })
}

fn overlaps(edits: &[Edit], range: &std::ops::Range<usize>) -> bool {
    let first = edits.partition_point(|edit| edit.range.end <= range.start);
    edits
        .get(first)
        .is_some_and(|edit| edit.range.start < range.end)
}

fn escape_label(label: &str) -> String {
    let mut escaped = String::new();
    for ch in label.chars() {
        if matches!(ch, '\\' | '[' | ']' | '*' | '_' | '`' | '<' | '>') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

fn escape_url(url: &str) -> String {
    let mut escaped = String::new();
    for ch in url.chars() {
        if matches!(ch, ' ' | '(' | ')' | '<' | '>') {
            write!(escaped, "%{:02X}", ch as u32).expect("writing to a String succeeds");
        } else {
            escaped.push(ch);
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use crate::{
        compile::{
            CompileFormat, CompileSection, CompileSectionRole, CompileSettings, MarkdownSettings,
            MarkdownSyntax, Replacement, SectionLayout,
        },
        project::Project,
        rich_text::{ImageSource, RichText},
    };
    use std::collections::BTreeMap;

    #[test]
    fn pandoc_word_renders_heading_and_image_after_length_changing_replacement() {
        let mut project = Project::new("Fixture");
        let item = &mut project.items[0].children[0];
        item.title = "Generated heading".into();
        item.text = "α\n\n\n\n## Authored heading".into();
        let mut rich = RichText::default();
        let id = rich
            .insert_image(
                &mut item.text,
                "α\n\n".len(),
                "Image [alt]".into(),
                ImageSource::Embedded("".into()),
            )
            .unwrap();
        item.rich_text = Some(rich);
        let item = &project.items[0].children[0];
        let sections = [CompileSection {
            item,
            role: CompileSectionRole::MainText,
        }];
        let mut settings = CompileSettings {
            format: CompileFormat::PandocWord,
            markdown: MarkdownSettings {
                heading_level: Some(1),
                syntax: MarkdownSyntax::Pandoc,
                ..Default::default()
            },
            section_layouts: BTreeMap::from([(item.id, SectionLayout::TitleAndText)]),
            replacements: vec![Replacement {
                find: "α".into(),
                replace: "Longer 😀".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        settings.markdown_project_metadata.0.clear();
        let mut images = Vec::new();
        let rendered = settings
            .renderer(&project, "Fixture")
            .render_sections_with_images(&sections, &mut images)
            .join("\n\n");
        let (name, image) = &images[0];
        assert_eq!(images.len(), 1);
        assert_eq!(image.id, id);
        assert_eq!(
            rendered,
            format!(
                "# Generated heading\n\nLonger 😀\n\n![Image \\[alt\\]]({name})\n\n## Authored heading"
            )
        );
    }
}
