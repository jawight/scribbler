use std::{fmt::Write, io, ops::Range, path::Path};

use crate::{
    project::Item,
    rich_text::{
        AnnotationKind, CharacterFormat, FormatSpan, RevisionLevel, RevisionSettings, TextColor,
    },
    scriptwriting::{Element, ScriptDocument},
};

use super::{CompileRenderer, CompileSection, CompileSectionRole, RenderedSection};

const HEADER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<FinalDraft DocumentType=\"Script\" Template=\"No\" Version=\"1\">\n<Content>\n";

#[derive(Default)]
struct ParagraphOptions<'a> {
    script: Option<&'a ScriptDocument>,
    elements: &'a [(usize, Element)],
    notes: &'a [ScriptNote<'a>],
    revisions: Option<RevisionSettings>,
    starts_new_page: bool,
    scene_title: Option<&'a str>,
    scene_summary: Option<&'a str>,
}

struct ScriptNote<'a> {
    range: Range<usize>,
    body: &'a str,
}

pub(crate) fn export_individual(
    item: &Item,
    revisions: RevisionSettings,
    path: &Path,
) -> io::Result<()> {
    let mut xml = HEADER.to_owned();
    let mut notes = item
        .rich_text
        .iter()
        .flat_map(|rich| rich.annotations())
        .filter_map(|note| {
            if !matches!(
                note.kind,
                AnnotationKind::Comment | AnnotationKind::Footnote
            ) {
                return None;
            }
            item.text.get(note.range.clone())?;
            Some(ScriptNote {
                range: note.range.clone(),
                body: &note.body,
            })
        })
        .collect::<Vec<_>>();
    notes.sort_by_key(|note| note.range.end);
    paragraphs(
        &mut xml,
        &item.text,
        item.rich_text.as_ref().map_or(&[], |rich| rich.spans()),
        ParagraphOptions {
            script: item.script.as_ref(),
            notes: &notes,
            revisions: Some(revisions),
            ..Default::default()
        },
    );
    finish(&mut xml, Some(revisions), None, None);
    crate::writing::write_output(xml.as_bytes(), path)
}

pub(crate) fn encode_sync_fdx(
    text: &str,
    rich: Option<&crate::rich_text::RichText>,
    script: Option<&ScriptDocument>,
) -> Vec<u8> {
    let mut xml = HEADER.to_owned();
    paragraphs(
        &mut xml,
        text,
        rich.map_or(&[], |rich| rich.spans()),
        ParagraphOptions {
            script,
            ..Default::default()
        },
    );
    finish(&mut xml, None, None, None);
    xml.into_bytes()
}

impl CompileRenderer<'_> {
    pub fn export_final_draft(
        &mut self,
        sections: &[CompileSection<'_>],
        settings: RevisionSettings,
        path: &Path,
    ) -> io::Result<()> {
        let revisions = self.settings.fdx_include_revisions().then_some(settings);
        let screenplay = self.settings.is_fdx_screenplay();
        let sentence_breaks = self.settings.fdx_keep_sentences_together();
        let title_page = (self.settings.fdx_first_document_title_page
            && self.settings.fdx_allows_title_page(self.project))
        .then(|| {
            sections.iter().find(|section| {
                section.role == CompileSectionRole::MainText
                    && section.item.kind == crate::project::Kind::Text
                    && !section.item.text.trim().is_empty()
            })
        })
        .flatten()
        .filter(|section| {
            !section
                .item
                .script
                .as_ref()
                .is_some_and(ScriptDocument::enabled)
        })
        .map(|section| section.item.id);
        let named_notes = self.named_footnotes(sections);
        self.prepare_text_sections(sections, &named_notes);
        let mut xml = HEADER.to_owned();
        let mut title_xml = None;
        let mut pending_page_break = false;
        let ordinary = || ParagraphOptions {
            revisions,
            ..Default::default()
        };
        let mut first = true;
        for section in sections {
            let item = section.item;
            let layout = self.settings.layout(self.project, item);
            let opening = first || (screenplay && (pending_page_break || layout.break_before()));
            let parts = self.render_parts(item, layout, &named_notes, Some(opening));
            first &= !parts.has_word_content();
            let RenderedSection {
                title,
                synopsis,
                notes,
                text,
                formats,
                annotations,
                script_paragraphs,
                ..
            } = parts;
            if title_page == Some(item.id) {
                if let Some(text) = text {
                    let mut content = String::new();
                    paragraphs(&mut content, &text, &formats, ordinary());
                    title_xml = Some(content);
                }
                continue;
            }
            for part in [title, synopsis].into_iter().flatten() {
                paragraphs(&mut xml, &part, &[], ordinary());
            }
            if let Some(notes) = notes.as_ref().filter(|_| !self.settings.notes_after_text) {
                paragraphs(&mut xml, notes, &[], ordinary());
            }
            if let Some(text) = text.filter(|text| !screenplay || !text.is_empty()) {
                let notes = annotations
                    .iter()
                    .map(|note| ScriptNote {
                        range: note.anchor_start.unwrap_or(note.end)..note.end,
                        body: note.body,
                    })
                    .collect::<Vec<_>>();
                let script = item
                    .script
                    .as_ref()
                    .filter(|script| script.enabled() && text == item.text);
                paragraphs(
                    &mut xml,
                    &text,
                    &formats,
                    ParagraphOptions {
                        script,
                        elements: &script_paragraphs,
                        notes: &notes,
                        revisions,
                        starts_new_page: screenplay
                            && (pending_page_break || layout.break_before()),
                        scene_title: self
                            .settings
                            .fdx_scene_titles
                            .then_some(item.title.as_str()),
                        scene_summary: item
                            .synopsis
                            .as_deref()
                            .filter(|_| self.settings.fdx_scene_summaries),
                    },
                );
                pending_page_break = layout.break_after();
            }
            if let Some(notes) = notes.as_ref().filter(|_| self.settings.notes_after_text) {
                paragraphs(&mut xml, notes, &[], ordinary());
            }
        }
        finish(
            &mut xml,
            revisions,
            title_xml.as_deref(),
            (screenplay || self.settings.fdx_keep_sentences_together.is_some())
                .then_some(sentence_breaks),
        );
        crate::writing::write_output(xml.as_bytes(), path)
    }
}

fn finish(
    xml: &mut String,
    revisions: Option<RevisionSettings>,
    title_page: Option<&str>,
    sentence_breaks: Option<bool>,
) {
    xml.push_str("</Content>\n");
    if let Some(title_page) = title_page {
        xml.push_str("<TitlePage><Content>\n");
        xml.push_str(title_page);
        xml.push_str("</Content></TitlePage>\n");
    }
    if let Some(keep_together) = sentence_breaks {
        let value = if keep_together { "Yes" } else { "No" };
        writeln!(
            xml,
            "<PageLayout BreakDialogueAndActionAtSentences=\"{value}\"/>"
        )
        .unwrap();
    }
    if let Some(settings) = revisions {
        xml.push_str("<Revisions>\n");
        for level in RevisionLevel::ALL {
            let color = fdx_color(settings.color(level));
            writeln!(
                    xml,
                    "<Revision Color=\"{color}\" Id=\"{}\" Mark=\"*\" Name=\"{}\" PageColor=\"#FFFFFFFFFFFF\" Style=\"Full Page\"/>",
                    level as usize + 1,
                    level.title(),
                ).unwrap();
        }
        xml.push_str("</Revisions>\n");
    }
    xml.push_str("</FinalDraft>\n");
}

fn paragraphs(xml: &mut String, text: &str, spans: &[FormatSpan], options: ParagraphOptions<'_>) {
    let ParagraphOptions {
        script,
        elements,
        notes,
        revisions,
        starts_new_page,
        scene_title,
        scene_summary,
    } = options;
    let mut first_scene = true;
    let mut elements = elements.iter().peekable();
    let mut spans = spans.iter().peekable();
    let mut notes = notes.iter().peekable();
    let mut start = 0;
    for (index, paragraph) in text.split('\n').enumerate() {
        let end = start + paragraph.len();
        let mut element = script.map_or(Element::Action, |script| script.kind(index));
        while let Some(&(offset, kind)) = elements.next_if(|(offset, _)| *offset <= start) {
            if offset == start {
                element = kind;
            }
        }
        let kind = match element {
            Element::GeneralText | Element::GeneralTextCentered => "General",
            Element::TimeText | Element::SpeakerTimeText => "Action",
            kind => kind.label(),
        };
        write!(xml, "<Paragraph Type=\"{kind}\"").unwrap();
        if starts_new_page && index == 0 {
            xml.push_str(" StartsNewPage=\"Yes\"");
        }
        if element == Element::GeneralTextCentered {
            xml.push_str(" Alignment=\"Center\"");
        }
        xml.push('>');
        let mut cursor = start;
        while let Some(span) = spans.peek() {
            if span.range.end <= cursor {
                spans.next();
                continue;
            }
            if span.range.start >= end {
                break;
            }
            if span.range.start > cursor {
                run(
                    xml,
                    text,
                    cursor..span.range.start,
                    CharacterFormat::default(),
                    revisions,
                );
            }
            let range = cursor.max(span.range.start)..end.min(span.range.end);
            cursor = range.end;
            run(xml, text, range, span.format, revisions);
        }
        if cursor < end || start == end {
            run(
                xml,
                text,
                cursor..end,
                CharacterFormat::default(),
                revisions,
            );
        }
        while let Some(note) = notes.next_if(|note| note.range.end <= end) {
            let from = note.range.start.max(start);
            let to = note.range.end;
            let range = text.get(start..from).zip(text.get(start..to));
            xml.push_str("<ScriptNote");
            if let Some((prefix, through_anchor)) = range
                && from < to
            {
                write!(
                    xml,
                    " Range=\"{},{}\"",
                    prefix.encode_utf16().count(),
                    through_anchor.encode_utf16().count()
                )
                .unwrap();
            }
            xml.push('>');
            for line in note.body.split('\n') {
                xml.push_str("<Paragraph><Text>");
                escape_text(xml, line);
                xml.push_str("</Text></Paragraph>");
            }
            xml.push_str("</ScriptNote>");
        }
        if element == Element::Scene && first_scene {
            first_scene = false;
            if scene_title.is_some() || scene_summary.is_some() {
                xml.push_str("<SceneProperties>");
                for (tag, value) in [("Title", scene_title), ("Summary", scene_summary)] {
                    if let Some(value) = value {
                        write!(xml, "<{tag}>").unwrap();
                        escape_text(xml, value);
                        write!(xml, "</{tag}>").unwrap();
                    }
                }
                xml.push_str("</SceneProperties>");
            }
        }
        xml.push_str("</Paragraph>\n");
        start = end + 1;
    }
}

fn run(
    xml: &mut String,
    text: &str,
    range: Range<usize>,
    format: CharacterFormat,
    revisions: Option<RevisionSettings>,
) {
    let Some(text) = text.get(range) else { return };
    xml.push_str("<Text");
    if let Some(color) = format.foreground {
        let revision_id = revisions.and_then(|settings| {
            settings
                .colors
                .iter()
                .position(|&configured| configured == color)
        });
        if let Some(index) = revision_id {
            write!(xml, " RevisionID=\"{}\"", index + 1).unwrap();
        }
        write!(xml, " Color=\"{}\"", fdx_color(color)).unwrap();
    }
    if let Some(color) = format.highlight {
        write!(xml, " Background=\"{}\"", fdx_color(color)).unwrap();
    }
    let styles = [
        (format.bold, "Bold"),
        (format.italic, "Italic"),
        (format.underline, "Underline"),
        (format.strikethrough, "Strikeout"),
    ]
    .into_iter()
    .filter_map(|(enabled, style)| enabled.then_some(style))
    .collect::<Vec<_>>();
    if !styles.is_empty() {
        write!(xml, " Style=\"{}\"", styles.join("+")).unwrap();
    }
    xml.push('>');
    escape_text(xml, text);
    xml.push_str("</Text>");
}

fn fdx_color(color: TextColor) -> String {
    let [red, green, blue] =
        [color.red, color.green, color.blue].map(|channel| u16::from(channel) * 257);
    format!("#{red:04X}{green:04X}{blue:04X}")
}

fn escape_text(xml: &mut String, text: &str) {
    let valid = |ch: char| {
        matches!(ch, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
            && ch != crate::rich_text::IMAGE_MARKER
    };
    if text.chars().all(valid) {
        xml.push_str(&quick_xml::escape::escape(text));
    } else {
        let normalized: String = text.chars().filter(|&ch| valid(ch)).collect();
        xml.push_str(&quick_xml::escape::escape(&normalized));
    }
}
