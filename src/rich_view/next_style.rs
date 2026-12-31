use std::ops::Range;

use eframe::egui::{self, Ui};
use scribbler::{
    project::Item,
    rich_text::{
        CharacterFormat, FontFormat, FormatChange, FormattingLibrary, NamedStyle, ParagraphFormat,
        RichText, StyleKind, paragraph_breaks,
    },
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Choice {
    #[default]
    None,
    ThisStyle,
    Existing(Uuid),
}

impl Choice {
    pub(super) fn resolve(self, current: Uuid) -> Option<Uuid> {
        match self {
            Self::None => None,
            Self::ThisStyle => Some(current),
            Self::Existing(id) => Some(id),
        }
    }
}

fn paragraph_targets(library: &FormattingLibrary) -> Vec<&NamedStyle> {
    let mut targets: Vec<_> = library
        .styles
        .iter()
        .filter(|style| style.kind.is_paragraph())
        .collect();
    targets.sort_by_cached_key(|style| style.name.to_lowercase());
    targets
}

pub(super) fn picker(
    ui: &mut Ui,
    library: &FormattingLibrary,
    choice: &mut Choice,
    creating: bool,
) {
    let targets = paragraph_targets(library);
    let label = match *choice {
        Choice::ThisStyle => "This Style",
        Choice::Existing(id) => targets
            .iter()
            .find(|style| style.id == id)
            .map_or("None", |style| &style.name),
        Choice::None => "None",
    };
    egui::ComboBox::from_label("Next Style")
        .selected_text(label)
        .show_ui(ui, |ui| {
            ui.selectable_value(choice, Choice::None, "None");
            if creating {
                ui.selectable_value(choice, Choice::ThisStyle, "This Style");
            }
            for style in targets {
                ui.selectable_value(choice, Choice::Existing(style.id), &style.name);
            }
        });
}

#[derive(Clone, Default)]
pub(super) struct Settings {
    pub(super) next: Choice,
    family: bool,
    size: bool,
}

impl Settings {
    pub(super) fn existing(style: &NamedStyle, library: &FormattingLibrary) -> Self {
        Self {
            next: style
                .next_style
                .filter(|id| style.kind.is_paragraph() && paragraph_style(library, *id).is_some())
                .map_or(Choice::None, Choice::Existing),
            family: style.font.is_some() && style.include_font_family,
            size: style.font.is_some() && style.include_font_size,
        }
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, library: &FormattingLibrary, creating: bool) {
        picker(ui, library, &mut self.next, creating);
        ui.checkbox(&mut self.family, "Include font family");
        ui.checkbox(&mut self.size, "Include font size");
    }

    pub(super) fn apply(&self, style: &mut NamedStyle, sample: Option<FontFormat>) {
        style.next_style = style
            .kind
            .is_paragraph()
            .then(|| self.next.resolve(style.id))
            .flatten();
        if style.kind.is_paragraph() {
            style.font = (self.family || self.size).then(|| {
                sample
                    .or_else(|| style.font.clone())
                    .unwrap_or_else(default_font)
            });
            style.include_font_family = self.family;
            style.include_font_size = self.size;
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Attributes {
    pub(super) character: CharacterFormat,
    pub(super) font: Option<FontFormat>,
    pub(super) paragraph: Option<ParagraphFormat>,
}

impl Attributes {
    fn at(rich: &RichText, byte: usize, paragraph: usize) -> Self {
        Self {
            character: rich.format_at(byte),
            font: font_at(rich, byte),
            paragraph: rich.paragraph_style_at(paragraph),
        }
    }

    fn apply(&self, rich: &mut RichText, text: &str, range: Range<usize>) {
        if let Some(paragraph) = &self.paragraph {
            rich.apply_paragraph_style(range.start, paragraph.clone());
        } else {
            rich.clear_paragraph_style(range.start);
        }
        rich.apply(text, range.clone(), FormatChange::Set(self.character));
        rich.set_font(text, range, self.font.clone());
    }
}

pub(super) fn font_at(rich: &RichText, byte: usize) -> Option<FontFormat> {
    rich.fonts()
        .iter()
        .find(|span| span.range.contains(&byte))
        .map(|span| span.format.clone())
}

pub(super) fn default_font() -> FontFormat {
    FontFormat {
        family: super::USER_FONT.into(),
        half_points: (super::DEFAULT_BODY_SIZE * 1.5) as u16,
    }
}

fn breaks(item: &Item) -> impl Iterator<Item = Range<usize>> + '_ {
    let soft = item
        .rich_text
        .as_ref()
        .map_or(&[][..], RichText::soft_breaks);
    paragraph_breaks(&item.text).filter(|line| soft.binary_search(&line.start).is_err())
}

pub(super) fn paragraph_start(item: &Item, byte: usize) -> usize {
    breaks(item)
        .take_while(|line| line.end <= byte)
        .last()
        .map_or(0, |line| line.end)
}

fn paragraph_style(library: &FormattingLibrary, id: Uuid) -> Option<&NamedStyle> {
    library
        .styles
        .iter()
        .find(|style| style.id == id && style.kind.is_paragraph())
}

fn after_paragraph(item: &Item, library: &FormattingLibrary, at: usize) -> Option<Attributes> {
    let rich = item.rich_text.as_ref()?;
    let start = paragraph_start(item, at);
    let end = breaks(item)
        .find(|line| line.start >= at)
        .map_or(item.text.len(), |line| line.end);
    let byte = if start == at {
        at
    } else {
        item.text[..at].char_indices().next_back()?.0
    };
    let mut current = Attributes::at(rich, byte, start);
    let spans = rich
        .spans()
        .iter()
        .filter(|span| span.range.start < end && start < span.range.end);
    let source = if spans
        .clone()
        .any(|span| span.format.paragraph_named_style.is_some())
    {
        paragraph_style(library, current.character.paragraph_named_style?)?
    } else {
        current
            .character
            .named_style
            .and_then(|id| paragraph_style(library, id))
            .or_else(|| {
                spans
                    .filter_map(|span| span.format.named_style)
                    .find_map(|id| paragraph_style(library, id))
            })?
    };
    let Some(target) = source
        .next_style
        .and_then(|id| paragraph_style(library, id))
    else {
        return Some(Attributes::default());
    };
    if source.id == target.id {
        current.paragraph = current.paragraph.or_else(|| source.paragraph.clone());
        if current.character.paragraph_named_style.is_none()
            && current.character.named_style != Some(source.id)
        {
            current.character.paragraph_named_style = Some(source.id);
        }
        return Some(current);
    }

    let character = if target.kind == StyleKind::Paragraph {
        let mut carry = current.character;
        carry.heading_level = None;
        carry.named_style = carry.named_style.filter(|id| {
            library
                .styles
                .iter()
                .any(|style| style.id == *id && style.kind == StyleKind::Character)
        });
        carry
    } else {
        CharacterFormat {
            named_style: None,
            ..target.format
        }
    };
    if let Some(font) = &target.font
        && (target.include_font_family || target.include_font_size)
    {
        let mut effective = current.font.take().unwrap_or_else(default_font);
        if target.include_font_family {
            effective.family.clone_from(&font.family);
        }
        if target.include_font_size {
            effective.half_points = font.half_points;
        }
        current.font = Some(effective);
    }
    Some(Attributes {
        character: CharacterFormat {
            paragraph_named_style: Some(target.id),
            ..character
        },
        font: current.font,
        paragraph: target.paragraph.clone(),
    })
}

pub(super) fn blank_typing(
    item: &Item,
    library: &FormattingLibrary,
    at: usize,
) -> Option<Attributes> {
    let mut lines = breaks(item);
    let previous = lines.find(|line| line.end >= at)?;
    if previous.end != at {
        return None;
    }
    let destination = after_paragraph(item, library, previous.start)?;
    if at == item.text.len() {
        return Some(destination);
    }
    lines.next().filter(|line| line.start == at)?;
    let rich = item.rich_text.as_ref()?;
    Some(Attributes::at(rich, at, at))
}

pub(super) enum Edit {
    Return {
        at: usize,
        destination: Option<(usize, Attributes)>,
        continuation: Option<ParagraphFormat>,
    },
    Type {
        at: usize,
        attributes: Attributes,
    },
}

impl Edit {
    pub(super) fn prepare(
        ui: &Ui,
        item: &Item,
        library: &FormattingLibrary,
        cursor: Option<&Range<usize>>,
    ) -> Option<Self> {
        let cursor = cursor.filter(|range| range.is_empty())?;
        let at = cursor.start;
        let (returning, typing) = ui.input(|input| {
            let returning = input.events.iter().any(|event| matches!(event,
                egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers, .. } if modifiers.is_none()
            ));
            let typing = input.events.iter().any(|event| matches!(event, egui::Event::Text(_) | egui::Event::Ime(egui::ImeEvent::Commit(_))));
            (returning, typing)
        });
        if returning {
            let line = breaks(item).find(|line| line.start >= at);
            let continuation = line.as_ref().map_or(item.text.len(), |line| line.start) > at;
            let destination = (!continuation)
                .then(|| {
                    after_paragraph(item, library, at)
                        .map(|attributes| (line.as_ref().map_or(0, Range::len), attributes))
                })
                .flatten();
            let continuation = continuation
                .then(|| {
                    item.rich_text
                        .as_ref()?
                        .paragraph_style_at(paragraph_start(item, at))
                })
                .flatten();
            Some(Self::Return {
                at,
                destination,
                continuation,
            })
        } else if typing {
            blank_typing(item, library, at).map(|attributes| Self::Type { at, attributes })
        } else {
            None
        }
    }

    pub(super) fn apply(
        &self,
        rich: &mut RichText,
        text: &str,
        inserted: &Range<usize>,
    ) -> Option<Range<usize>> {
        let has_break = |text: &str| text.contains(['\n', '\r', '\u{2028}', '\u{2029}']);
        match self {
            Self::Return {
                at,
                destination,
                continuation,
            } if inserted.start == *at
                && text[inserted.clone()].starts_with('\n')
                && !has_break(&text[*at + 1..inserted.end]) =>
            {
                let typed = *at + 1..inserted.end;
                if let Some((terminator_len, attributes)) = destination {
                    let end = typed.end + terminator_len;
                    if typed.start < end {
                        attributes.apply(rich, text, typed.start..end);
                    }
                    return (!typed.is_empty()).then_some(typed);
                }
                if let Some(paragraph) = continuation {
                    rich.apply_paragraph_style(typed.start, paragraph.clone());
                }
                None
            }
            Self::Type { at, attributes }
                if inserted.start == *at
                    && !inserted.is_empty()
                    && !has_break(&text[inserted.clone()]) =>
            {
                attributes.apply(rich, text, inserted.clone());
                Some(inserted.clone())
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;
