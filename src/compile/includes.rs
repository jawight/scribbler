use std::{
    borrow::Cow,
    cell::OnceCell,
    collections::{HashMap, HashSet},
    fs,
    ops::Range,
    path::{Path, PathBuf},
};

use uuid::Uuid;

use crate::{
    organization::ReferenceTarget,
    project::{Item, Kind},
    rich_text::{
        FontSpan, FormatSpan, ParagraphStyle, RichText, paragraph_breaks, remap_paragraph_styles,
    },
};

use super::{
    BodyLink, CompileFormat, CompileRenderer, document_variables, markdown_rich_text,
    substitute_placeholders, substitute_placeholders_with_ranges,
};

#[derive(Default)]
pub(super) struct Includes<'a> {
    items: OnceCell<Vec<&'a Item>>,
    titles: OnceCell<HashMap<String, &'a Item>>,
}

pub(super) struct Insertion {
    pub text: String,
    pub formatting: Option<InsertionFormatting>,
}

pub(super) struct InsertionFormatting {
    pub characters: Vec<FormatSpan>,
    pub fonts: Vec<FontSpan>,
    pub paragraphs: Option<InsertedParagraphs>,
}

pub(super) struct InsertedParagraphs {
    styles: Vec<ParagraphStyle>,
    standalone_start: Option<usize>,
}

impl InsertedParagraphs {
    pub(super) fn set_receiving_context(
        &mut self,
        text: &str,
        range: &Range<usize>,
        soft_breaks: &[usize],
    ) {
        let mut breaks = paragraph_breaks(text)
            .filter(|line_break| soft_breaks.binary_search(&line_break.start).is_err());
        let mut start = 0;
        let mut end = text.len();
        for line_break in &mut breaks {
            if line_break.end <= range.start {
                start = line_break.end;
            } else if line_break.start >= range.end {
                end = line_break.start;
                break;
            }
        }
        if text[start..range.start].trim().is_empty() && text[range.end..end].trim().is_empty() {
            self.standalone_start = Some(start);
        }
    }

    pub(super) fn insert(self, target: &mut Vec<ParagraphStyle>, offset: usize) {
        if let Some(start) = self.standalone_start {
            target.retain(|style| style.start != start);
        }
        target.extend(self.styles.into_iter().filter_map(|style| {
            let start = if style.start == 0 {
                self.standalone_start?
            } else {
                offset + style.start
            };
            Some(ParagraphStyle { start, ..style })
        }));
        target.sort_by_key(|style| style.start);
    }
}

#[derive(Default)]
pub(super) struct ExpansionPass {
    visited: HashSet<Uuid>,
    invalid_utf8: bool,
}

impl<'a> Includes<'a> {
    pub(super) fn resolve(
        &self,
        renderer: &CompileRenderer<'a>,
        receiver: Option<&Item>,
        include: Marker<'_>,
        link: Option<&ReferenceTarget>,
        pass: &mut ExpansionPass,
    ) -> Option<Insertion> {
        if pass.invalid_utf8 {
            return None;
        }
        if let Some(receiver) = receiver {
            pass.visited.insert(receiver.id);
        }
        let path = if let Marker::Named(argument) = include {
            let expanded;
            let argument = if argument.contains("<$") {
                let receiver = receiver?;
                expanded = substitute_placeholders(argument, |variable, _, _| {
                    document_variables::resolve(renderer.project, receiver, variable)
                })?;
                &expanded
            } else {
                argument
            };
            if argument.is_empty() {
                return None;
            }
            let titles = self.titles.get_or_init(|| {
                let mut titles = HashMap::new();
                for item in self.eligible_items(renderer) {
                    titles.entry(title_key(&item.title)).or_insert(*item);
                }
                titles
            });
            let item = titles.get(&title_key(argument)).copied();
            if let Some(item) = item.filter(|item| pass.visited.insert(item.id)) {
                return Some(self.binder_content(renderer, item, pass));
            }
            named_path(argument, renderer.settings.project_path.as_deref())?
        } else {
            match link? {
                ReferenceTarget::Item(id) => {
                    let item = self
                        .eligible_items(renderer)
                        .iter()
                        .find(|item| item.id == *id)
                        .filter(|item| pass.visited.insert(item.id))?;
                    return Some(self.binder_content(renderer, item, pass));
                }
                ReferenceTarget::External(url) => file_url_path(url)?,
            }
        };
        if !path.is_file() {
            return None;
        }
        let extension = path.extension()?.to_str()?;
        if extension.eq_ignore_ascii_case("txt") || extension.eq_ignore_ascii_case("text") {
            let text = if renderer.settings.format == CompileFormat::PlainText {
                if matches!(include, Marker::Linked) {
                    return None;
                }
                let Ok(text) = String::from_utf8(fs::read(path).ok()?) else {
                    pass.invalid_utf8 = true;
                    return None;
                };
                text
            } else {
                fs::read_to_string(path).ok()?
            };
            Some(Insertion {
                text,
                formatting: None,
            })
        } else if extension.eq_ignore_ascii_case("rtf") {
            external_rtf(renderer, &path)
        } else {
            None
        }
    }

    fn eligible_items(&self, renderer: &CompileRenderer<'a>) -> &[&'a Item] {
        self.items
            .get_or_init(|| eligible_items(&renderer.project.items))
    }

    fn binder_content(
        &self,
        renderer: &CompileRenderer<'a>,
        item: &Item,
        pass: &mut ExpansionPass,
    ) -> Insertion {
        let mut input = CompileRenderer::body_input(item, &item.text, 0);
        input.formats = output_formats(renderer, item.rich_text.as_ref(), &item.text);
        let preserve_paragraph_styles = renderer.settings.format.is_word_processing()
            || matches!(renderer.settings.format, CompileFormat::Print | CompileFormat::Pdf);
        if preserve_paragraph_styles && let Some(rich) = &item.rich_text {
            input.paragraph_styles = rich.paragraph_styles().to_vec();
            input.fonts = rich.fonts().to_vec();
            input.soft_breaks = rich.soft_breaks().to_vec();
        }
        input.apply_script_prefixes(&renderer.script_prefixes(item), 0, &[]);
        input.strip_image_markers();
        let mut insertions = HashMap::new();
        let mut edits = Vec::new();
        if let Some(text) = substitute_placeholders_with_ranges(
            &input.text,
            |tag, range, _, escaped| {
                let include = marker(tag)?;
                if escaped {
                    return Some(Cow::Borrowed(""));
                }
                let link = complete_link(&input.links, &range);
                let insertion = self.resolve(renderer, Some(item), include, link, pass)?;
                if let Some(mut formatting) = insertion.formatting {
                    if let Some(paragraphs) = &mut formatting.paragraphs {
                        paragraphs.set_receiving_context(&input.text, &range, &input.soft_breaks);
                    }
                    insertions.insert(range.start, formatting);
                }
                Some(Cow::Owned(insertion.text))
            },
            |range, len| edits.push((range, len)),
        ) {
            for (range, len) in edits.into_iter().rev() {
                markdown_rich_text::remap_spans(&mut input.formats, &range, len);
                remap_paragraph_styles(&mut input.paragraph_styles, &range, len);
                markdown_rich_text::remap_spans(&mut input.fonts, &range, len);
                if let Some(formatting) = insertions.remove(&range.start) {
                    replace_formats(
                        &mut input.formats,
                        range.start..range.start + len,
                        formatting.characters,
                    );
                    replace_formats(
                        &mut input.fonts,
                        range.start..range.start + len,
                        formatting.fonts,
                    );
                    if let Some(paragraphs) = formatting.paragraphs {
                        paragraphs.insert(&mut input.paragraph_styles, range.start);
                    }
                }
            }
            input.text = Cow::Owned(text);
        }
        Insertion {
            text: input.text.into_owned(),
            formatting: Some(InsertionFormatting {
                characters: input.formats,
                fonts: input.fonts,
                paragraphs: preserve_paragraph_styles.then_some(InsertedParagraphs {
                    styles: input.paragraph_styles,
                    standalone_start: None,
                }),
            }),
        }
    }
}

pub(super) enum Marker<'a> {
    Named(&'a str),
    Linked,
}

pub(super) fn marker(tag: &str) -> Option<Marker<'_>> {
    if let Some((keyword, argument)) = tag.split_once(':') {
        return keyword
            .eq_ignore_ascii_case("include")
            .then_some(Marker::Named(argument));
    }
    tag.eq_ignore_ascii_case("include")
        .then_some(Marker::Linked)
}

pub(super) fn complete_link<'a>(
    links: &'a [BodyLink],
    range: &Range<usize>,
) -> Option<&'a ReferenceTarget> {
    let index = links
        .binary_search_by_key(&range.start, |link| link.range.start)
        .ok()?;
    let link = &links[index];
    (link.complete && link.range == *range).then_some(&link.target)
}

pub(super) fn replace_formats<T: Clone>(
    formats: &mut Vec<FormatSpan<T>>,
    range: Range<usize>,
    insertion: Vec<FormatSpan<T>>,
) {
    if range.is_empty() {
        return;
    }
    let start = formats.partition_point(|span| span.range.end <= range.start);
    let end = formats.partition_point(|span| span.range.start < range.end);
    let prefix = formats
        .get(start)
        .filter(|span| span.range.start < range.start)
        .map(|span| FormatSpan {
            range: span.range.start..range.start,
            format: span.format.clone(),
        });
    let suffix = formats
        .get(end.saturating_sub(1))
        .filter(|span| span.range.start < range.end && span.range.end > range.end)
        .map(|span| FormatSpan {
            range: range.end..span.range.end,
            format: span.format.clone(),
        });
    formats.splice(
        start..end,
        prefix
            .into_iter()
            .chain(insertion.into_iter().map(|mut span| {
                span.range.start += range.start;
                span.range.end += range.start;
                span
            }))
            .chain(suffix),
    );
}

fn title_key(title: &str) -> String {
    title
        .chars()
        .map(|character| match character {
            '‘' | '’' => '\'',
            '“' | '”' => '"',
            _ => character,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

fn eligible_items(items: &[Item]) -> Vec<&Item> {
    let mut result = Vec::new();
    let mut pending: Vec<_> = items.iter().rev().collect();
    while let Some(item) = pending.pop() {
        if item.kind == Kind::Trash {
            continue;
        }
        if matches!(item.kind, Kind::Text | Kind::Folder) && item.external_media.is_none() {
            result.push(item);
        }
        pending.extend(item.children.iter().rev());
    }
    result
}

fn named_path(argument: &str, project_path: Option<&Path>) -> Option<PathBuf> {
    let path = PathBuf::from(argument);
    match path.try_exists() {
        Ok(false) if path.is_relative() => Some(project_path?.parent()?.join(path)),
        _ => Some(path),
    }
}

pub(super) fn file_url_path(address: &str) -> Option<PathBuf> {
    let (scheme, location) = address.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file") || location.contains(['?', '#']) {
        return None;
    }
    let path = if let Some(authority) = location.strip_prefix("//") {
        let (host, _) = authority.split_once('/')?;
        if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
            return None;
        }
        &authority[host.len()..]
    } else {
        location
    };
    if !path.starts_with('/') {
        return None;
    }
    let mut decoded = Vec::with_capacity(path.len());
    let mut bytes = path.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            decoded.push((16 * high + low) as u8);
        } else {
            decoded.push(byte);
        }
    }
    (!decoded.contains(&0)).then_some(())?;
    Some(PathBuf::from(String::from_utf8(decoded).ok()?))
}

fn output_formats(
    renderer: &CompileRenderer<'_>,
    rich: Option<&RichText>,
    text: &str,
) -> Vec<FormatSpan> {
    let Some(rich) = rich else { return Vec::new() };
    let settings = renderer.settings;
    if settings.format.is_word_processing()
        || matches!(
            settings.format,
            super::CompileFormat::Ebook
                | super::CompileFormat::Epub2
                | super::CompileFormat::Print
                | super::CompileFormat::Pdf
        )
    {
        rich.spans().to_vec()
    } else if settings.format.is_markdown() && settings.markdown.convert_rich_text {
        markdown_rich_text::spans(rich.spans(), text, &settings.markdown.raw_markup_styles)
    } else {
        Vec::new()
    }
}

#[cfg(target_os = "macos")]
fn external_rtf(renderer: &CompileRenderer<'_>, path: &Path) -> Option<Insertion> {
    let bytes = fs::read(path).ok()?;
    let (text, rich) = crate::interchange::decode_rtf_text(&bytes).ok()?;
    let mut input = super::RenderInput::plain(&text);
    input.formats = output_formats(renderer, rich.as_ref(), &text);
    let preserve_paragraph_styles = renderer.settings.format.is_word_processing()
            || matches!(renderer.settings.format, CompileFormat::Print | CompileFormat::Pdf);
    if preserve_paragraph_styles && let Some(rich) = &rich {
        input.paragraph_styles = rich.paragraph_styles().to_vec();
        input.fonts = rich.fonts().to_vec();
    }
    input.strip_image_markers();
    Some(Insertion {
        text: input.text.into_owned(),
        formatting: Some(InsertionFormatting {
            characters: input.formats,
            fonts: input.fonts,
            paragraphs: preserve_paragraph_styles.then_some(InsertedParagraphs {
                styles: input.paragraph_styles,
                standalone_start: None,
            }),
        }),
    })
}

#[cfg(not(target_os = "macos"))]
fn external_rtf(_: &CompileRenderer<'_>, _: &Path) -> Option<Insertion> {
    None
}
