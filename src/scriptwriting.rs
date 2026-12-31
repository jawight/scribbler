use crate::rich_text::{
    FormatChange, ParagraphAlignment, ParagraphFormat, ParagraphTabStop, RichText, TabAlignment,
    TextColor, WritingDirection,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, ops::Range};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Element {
    Scene,
    #[default]
    Action,
    Character,
    Dialogue,
    Parenthetical,
    Transition,
    TimeText,
    SpeakerTimeText,
    GeneralText,
    GeneralTextCentered,
    Shot,
    Custom(u32),
}

impl Element {
    pub const ALL: [Self; 6] = [
        Self::Scene,
        Self::Action,
        Self::Character,
        Self::Dialogue,
        Self::Parenthetical,
        Self::Transition,
    ];
    pub const SCREENPLAY: [Self; 7] = [
        Self::Scene,
        Self::Action,
        Self::Character,
        Self::Parenthetical,
        Self::Dialogue,
        Self::Transition,
        Self::Shot,
    ];
    pub const GENERAL: [Self; 2] = [Self::GeneralText, Self::GeneralTextCentered];
    pub const TRANSCRIPT: [Self; 2] = [Self::TimeText, Self::SpeakerTimeText];

    pub fn shortcut(self) -> char {
        match self {
            Self::Scene => 'S',
            Self::Action => 'A',
            Self::Character => 'C',
            Self::Dialogue => 'D',
            Self::Parenthetical => 'P',
            Self::Transition => 'T',
            Self::Shot => 'H',
            Self::TimeText => 'M',
            Self::SpeakerTimeText => 'K',
            Self::GeneralText => 'G',
            Self::GeneralTextCentered => 'E',
            Self::Custom(_) => ' ',
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Scene => "Scene Heading",
            Self::Action => "Action",
            Self::Character => "Character",
            Self::Dialogue => "Dialogue",
            Self::Parenthetical => "Parenthetical",
            Self::Transition => "Transition",
            Self::Shot => "Shot",
            Self::TimeText => "Time & Text",
            Self::SpeakerTimeText => "Speaker, Time & Text",
            Self::GeneralText => "General Text",
            Self::GeneralTextCentered => "General Text (Centered)",
            Self::Custom(_) => "Custom Element",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompletionAction {
    #[default]
    None,
    Return,
    Tab,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ElementCompletions {
    pub terms: Vec<String>,
    pub include_project: bool,
    pub delimiters: String,
    pub action: CompletionAction,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phrase: Option<PhraseCompletions>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct PhraseCompletions {
    pub learn: bool,
    pub start: String,
    pub end: String,
    pub newline_terms: Vec<String>,
}

impl ElementCompletions {
    fn is_default(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EmptyTabAction {
    Insert,
    GoTo,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MarginNumbering {
    #[default]
    Off,
    Left,
    Right,
    Both,
    Historical(i64),
}

impl MarginNumbering {
    pub const CHOICES: [Self; 4] = [Self::Off, Self::Left, Self::Right, Self::Both];

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left Margin",
            Self::Right => "Right Margin",
            Self::Both => "Both Margins",
            _ => "Off",
        }
    }

    pub(crate) fn from_name(name: &str) -> Self {
        for (short, choice) in ["Off", "Left", "Right", "Both"].into_iter().zip(Self::CHOICES) {
            if name.eq_ignore_ascii_case(short) || name.eq_ignore_ascii_case(choice.label()) {
                return choice;
            }
        }
        Self::Off
    }

    pub(crate) fn from_legacy(number: i64) -> Self {
        match number {
            0 => Self::Off,
            1 => Self::Left,
            2 => Self::Right,
            3 => Self::Both,
            other => Self::Historical(other),
        }
    }

    pub(crate) fn from_saved(name: &str) -> Self {
        name.parse().map_or_else(|_| Self::from_name(name), Self::from_legacy)
    }

    pub(crate) fn saved(self) -> String {
        match self {
            Self::Historical(value) => value.to_string(),
            _ => self.label().to_owned(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ElementFormat {
    pub indent: u8,
    pub italic: bool,
    pub enter: Element,
    pub tab: Element,
    #[serde(default)]
    pub tab_after_text: Option<Element>,
    #[serde(default)]
    pub empty_tab_insert: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty_tab_action: Option<EmptyTabAction>,
    #[serde(default)]
    pub populated_tab_insert: String,
    #[serde(default)]
    pub append_colon: bool,
    #[serde(default)]
    pub allow_tabs: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parentheses: Option<bool>,
    #[serde(default)]
    pub all_caps: Option<bool>,
    #[serde(default)]
    pub space_before_twips: i32,
    #[serde(default)]
    pub space_after_twips: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_tab_stop_twips: Option<i32>,
    #[serde(default, skip_serializing_if = "ElementCompletions::is_default")]
    pub completions: ElementCompletions,
    #[serde(default)]
    pub keep_with_next: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    numbering: String,
}

impl ElementFormat {
    pub fn new(indent: u8, italic: bool, enter: Element, tab: Element) -> Self {
        Self {
            indent,
            italic,
            enter,
            tab,
            tab_after_text: None,
            empty_tab_insert: String::new(),
            empty_tab_action: None,
            populated_tab_insert: String::new(),
            append_colon: false,
            allow_tabs: false,
            parentheses: None,
            all_caps: None,
            space_before_twips: 0,
            space_after_twips: 0,
            left_tab_stop_twips: None,
            completions: Default::default(),
            keep_with_next: false,
            numbering: String::new(),
        }
    }

    pub fn empty_tab_action(&self) -> EmptyTabAction {
        self.empty_tab_action.unwrap_or({
            if self.empty_tab_insert.is_empty() {
                EmptyTabAction::GoTo
            } else {
                EmptyTabAction::Insert
            }
        })
    }

    fn paragraph(&self) -> ParagraphFormat {
        ParagraphFormat {
            left_inset_twips: i32::from(self.indent) * 120,
            space_before_twips: self.space_before_twips,
            space_after_twips: self.space_after_twips,
            left_tab_stop_twips: self.left_tab_stop_twips,
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CustomElement {
    pub id: u32,
    pub label: String,
    pub shortcut: Option<char>,
    pub rules: ElementFormat,
    pub paragraph: ParagraphFormat,
    #[serde(default)]
    pub details: CustomElementDetails,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct CustomElementDetails {
    pub tab_stops: Vec<ScriptTabStop>,
    pub font_family: Option<String>,
    pub font_size_half_points: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bold_font: Option<crate::rich_text::FontFormat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic_font: Option<crate::rich_text::FontFormat>,
    pub bold: bool,
    pub underline: bool,
    pub strike: bool,
    pub parentheses: bool,
    pub keep_with_next: bool,
    pub style_delimiter: String,
    pub italics_after_delimiter: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foreground: Option<TextColor>,
    pub numbering: String,
    pub compile_prefix: String,
    pub compile_prefix_print_only: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ScriptTabStop {
    pub position_twips: i32,
    pub alignment: ParagraphAlignment,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct CustomFormat {
    name: String,
    elements: Vec<CustomElement>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ScriptFormat {
    elements: [ElementFormat; 6],
    #[serde(default = "default_order")]
    order: Vec<Element>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shot: Option<ElementFormat>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom: Option<CustomFormat>,
    #[serde(default = "transcript_elements")]
    transcript_elements: [ElementFormat; 2],
    #[serde(default)]
    pub transcript_tabs: TranscriptTabs,
}

fn transcript_elements() -> [ElementFormat; 2] {
    Element::TRANSCRIPT.map(|element| ElementFormat::new(0, false, element, element))
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TranscriptTabs {
    pub empty_time_line: String,
    pub after_speaker: String,
}

impl Default for TranscriptTabs {
    fn default() -> Self {
        Self {
            empty_time_line: "[{time:HH:mm:ss}]\t".to_owned(),
            after_speaker: ":\t[{time:HH:mm:ss}] ".to_owned(),
        }
    }
}

pub const DEFAULT_MEDIA_TIMESTAMP_PATTERN: &str = "HH:mm:ss";

/// Formats elapsed media time without wrapping at midnight.
pub fn format_media_timestamp(seconds: f64, pattern: &str) -> Option<String> {
    let milliseconds = std::time::Duration::try_from_secs_f64(seconds)
        .ok()?
        .as_millis();
    let pattern = if pattern.is_empty() {
        DEFAULT_MEDIA_TIMESTAMP_PATTERN
    } else {
        pattern
    };
    Some(
        pattern
            .replace("HH", &format!("{:02}", milliseconds / 3_600_000))
            .replace("mm", &format!("{:02}", milliseconds / 60_000 % 60))
            .replace("ss", &format!("{:02}", milliseconds / 1_000 % 60))
            .replace("SSS", &format!("{:03}", milliseconds % 1_000)),
    )
}

/// Expands the configured playback token, preserving its surrounding text.
pub fn expand_transcript_tab(template: &str, seconds: Option<f64>, pattern: &str) -> String {
    let token = template
        .match_indices(['{', '<'])
        .find_map(|(start, delimiter)| {
            let (name, closing) = if delimiter == "{" {
                ("{time", '}')
            } else {
                ("<$mediaPlaybackTime", '>')
            };
            let (argument, suffix) = template[start..].strip_prefix(name)?.split_once(closing)?;
            let stamp_pattern = if argument.is_empty() {
                pattern
            } else {
                let explicit = argument.strip_prefix(':')?;
                if explicit.contains(delimiter) || (delimiter == "<" && explicit.is_empty()) {
                    return None;
                }
                explicit
            };
            Some((&template[..start], stamp_pattern, suffix))
        });
    let Some((prefix, stamp_pattern, suffix)) = token else {
        return template.to_owned();
    };
    let stamp = match seconds.and_then(|seconds| format_media_timestamp(seconds, stamp_pattern)) {
        Some(stamp) => stamp,
        None if prefix
            .chars()
            .chain(suffix.chars())
            .any(char::is_alphanumeric) =>
        {
            "??".to_owned()
        }
        None => return "\t".to_owned(),
    };
    format!("{prefix}{stamp}{suffix}")
}

impl Default for ScriptFormat {
    fn default() -> Self {
        use Element::*;
        let mut format = former_screenplay().clone();
        let scene = format.element_mut(Scene);
        scene.space_before_twips = 480;
        scene.tab_after_text = Some(Action);
        scene.populated_tab_insert = " - ".into();
        let action = format.element_mut(Action);
        action.space_before_twips = 240;
        action.tab_after_text = Some(Action);
        let character = format.element_mut(Character);
        character.tab = Transition;
        character.tab_after_text = Some(Parenthetical);
        for (element, destination) in [
            (Parenthetical, Dialogue),
            (Dialogue, Parenthetical),
            (Transition, Scene),
        ] {
            format.element_mut(element).tab_after_text = Some(destination);
        }
        format.order = Element::SCREENPLAY.to_vec();
        format.shot = Some(shot_format().clone());
        format
    }
}

fn shot_format() -> &'static ElementFormat {
    static SHOT: std::sync::LazyLock<ElementFormat> = std::sync::LazyLock::new(|| {
        let mut shot = ElementFormat::new(0, false, Element::Action, Element::Shot);
        shot.space_before_twips = 480;
        shot.left_tab_stop_twips = Some(720);
        shot.tab_after_text = Some(Element::Shot);
        shot
    });
    &SHOT
}

fn former_screenplay() -> &'static ScriptFormat {
    use Element::*;
    static FORMER: std::sync::LazyLock<ScriptFormat> = std::sync::LazyLock::new(|| ScriptFormat {
        elements: [
            ElementFormat::new(0, false, Action, Action),
            ElementFormat::new(0, false, Action, Character),
            ElementFormat::new(16, false, Dialogue, Dialogue),
            ElementFormat::new(9, false, Action, Parenthetical),
            ElementFormat::new(13, true, Dialogue, Dialogue),
            ElementFormat::new(20, false, Scene, Scene),
        ],
        order: default_order(),
        shot: None,
        custom: None,
        transcript_elements: transcript_elements(),
        transcript_tabs: TranscriptTabs::default(),
    });
    &FORMER
}

fn default_order() -> Vec<Element> {
    Element::ALL.to_vec()
}

impl ScriptFormat {
    pub fn custom(name: String, elements: Vec<CustomElement>) -> Option<Self> {
        let mut identities = BTreeSet::new();
        if elements.is_empty() || !elements.iter().all(|element| identities.insert(element.id)) {
            return None;
        }
        Some(Self::legacy(name, Some(elements)))
    }

    pub(crate) fn legacy(name: String, elements: Option<Vec<CustomElement>>) -> Self {
        if let Some(elements) = elements {
            let mut format = former_screenplay().clone();
            format.order = elements.iter().map(|element| Element::Custom(element.id)).collect();
            format.custom = Some(CustomFormat { name, elements });
            return format;
        }
        let mut format = Self::default();
        if name != format.name() {
            format.custom = Some(CustomFormat { name, elements: Vec::new() });
        }
        format
    }

    pub fn is_custom(&self) -> bool {
        self.custom.is_some()
    }

    pub fn name(&self) -> &str {
        self.custom
            .as_ref()
            .map_or("Screenplay", |format| &format.name)
    }

    pub fn has_custom_foreground(&self) -> bool {
        self.custom.as_ref().is_some_and(|format| {
            format
                .elements
                .iter()
                .any(|element| element.details.foreground.is_some())
        })
    }

    pub fn custom_element(&self, kind: Element) -> Option<&CustomElement> {
        let Element::Custom(id) = kind else {
            return None;
        };
        self.custom
            .as_ref()?
            .elements
            .iter()
            .find(|element| element.id == id)
    }

    pub fn custom_element_mut(&mut self, kind: Element) -> Option<&mut CustomElement> {
        let Element::Custom(id) = kind else {
            return None;
        };
        self.custom
            .as_mut()?
            .elements
            .iter_mut()
            .find(|element| element.id == id)
    }

    pub fn label(&self, kind: Element) -> &str {
        self.custom_element(kind)
            .map_or(kind.label(), |element| &element.label)
    }

    pub fn shortcut(&self, kind: Element) -> Option<char> {
        match kind {
            Element::Custom(_) => self.custom_element(kind)?.shortcut,
            _ => Some(kind.shortcut()),
        }
    }

    pub fn element(&self, element: Element) -> &ElementFormat {
        use Element::*;
        static GENERAL: std::sync::LazyLock<[ElementFormat; 2]> = std::sync::LazyLock::new(|| {
            Element::GENERAL.map(|kind| ElementFormat::new(0, false, kind, kind))
        });
        match element {
            TimeText => &self.transcript_elements[0],
            SpeakerTimeText => &self.transcript_elements[1],
            GeneralText => &GENERAL[0],
            GeneralTextCentered => &GENERAL[1],
            Shot => self.shot.as_ref().unwrap_or_else(|| shot_format()),
            Custom(_) => self
                .custom_element(element)
                .map_or(&GENERAL[0], |entry| &entry.rules),
            builtin => {
                &self.elements[Element::ALL
                    .iter()
                    .position(|&kind| kind == builtin)
                    .expect("built-in element")]
            }
        }
    }

    pub fn element_mut(&mut self, element: Element) -> &mut ElementFormat {
        match element {
            Element::TimeText => &mut self.transcript_elements[0],
            Element::SpeakerTimeText => &mut self.transcript_elements[1],
            Element::Shot => self.shot.get_or_insert_with(|| shot_format().clone()),
            Element::GeneralText | Element::GeneralTextCentered => {
                panic!("General Text is not an editable script element")
            }
            Element::Custom(id) => {
                &mut self
                    .custom
                    .as_mut()
                    .and_then(|format| format.elements.iter_mut().find(|element| element.id == id))
                    .expect("custom element in format")
                    .rules
            }
            builtin => {
                &mut self.elements[Element::ALL
                    .iter()
                    .position(|&kind| kind == builtin)
                    .expect("built-in element")]
            }
        }
    }

    pub fn ordered_elements(&self) -> &[Element] {
        if self.custom.is_some() {
            return &self.order;
        }
        let elements: &[Element] = if self.shot.is_some() {
            &Element::SCREENPLAY
        } else {
            &Element::ALL
        };
        if self.order.len() == elements.len()
            && elements.iter().all(|kind| self.order.contains(kind))
        {
            &self.order
        } else {
            elements
        }
    }

    pub fn move_element(&mut self, from: usize, to: usize) -> bool {
        let order = self.ordered_elements();
        if from == to || from >= order.len() || to >= order.len() {
            return false;
        }
        self.order = order.to_vec();
        self.order.swap(from, to);
        true
    }

    pub fn automatic_parentheses(&self, kind: Element) -> bool {
        self.custom_element(kind).map_or_else(
            || {
                self.element(kind)
                    .parentheses
                    .unwrap_or(kind == Element::Parenthetical)
            },
            |role| role.details.parentheses,
        )
    }

    pub fn all_caps(&self, kind: Element) -> bool {
        self.element(kind).all_caps.unwrap_or(matches!(
            kind,
            Element::Scene | Element::Character | Element::Transition | Element::Shot
        ))
    }

    pub fn margin_numbering(&self, kind: Element) -> MarginNumbering {
        let name = self.custom_element(kind).map_or_else(
            || &self.element(kind).numbering,
            |entry| &entry.details.numbering,
        );
        MarginNumbering::from_saved(name)
    }

    pub fn set_margin_numbering(&mut self, kind: Element, numbering: MarginNumbering) {
        if let Some(role) = self.custom_element_mut(kind) {
            role.details.numbering = numbering.saved();
        } else {
            self.element_mut(kind).numbering = numbering.saved();
        }
    }

    pub fn fallback_screenplay() -> &'static Self {
        static FALLBACK: std::sync::LazyLock<ScriptFormat> = std::sync::LazyLock::new(|| {
            let mut format = ScriptFormat::default();
            for kind in [Element::Scene, Element::Action, Element::Dialogue, Element::Shot] {
                format.set_margin_numbering(kind, MarginNumbering::Left);
            }
            for kind in [Element::Character, Element::Parenthetical] {
                format.set_margin_numbering(kind, MarginNumbering::Historical(4));
            }
            format
        });
        &FALLBACK
    }

    pub fn paragraph_format(&self, kind: Element) -> ParagraphFormat {
        if let Some(element) = self.custom_element(kind) {
            let mut paragraph = element.paragraph.clone();
            if paragraph.tab_stops.is_empty() {
                paragraph.tab_stops = element
                    .details
                    .tab_stops
                    .iter()
                    .map(|stop| ParagraphTabStop {
                        position_twips: stop.position_twips,
                        alignment: match stop.alignment {
                            ParagraphAlignment::Center => TabAlignment::Center,
                            ParagraphAlignment::Right => TabAlignment::Right,
                            _ => TabAlignment::Left,
                        },
                        column_terminators: String::new(),
                    })
                    .collect();
            }
            if paragraph.left_tab_stop_twips.is_none() {
                paragraph.left_tab_stop_twips = paragraph.tab_stops.iter()
                    .find(|stop| stop.alignment == TabAlignment::Left)
                    .map(|stop| stop.position_twips);
            }
            paragraph.keep_with_next = role_keep(element.details.keep_with_next);
            return paragraph;
        }
        let mut style = self.element(kind).paragraph();
        style.keep_with_next = role_keep(self.element(kind).keep_with_next);
        if kind == Element::GeneralTextCentered {
            style.alignment = crate::rich_text::ParagraphAlignment::Center;
        }
        style
    }

    fn preserves_legacy_screenplay_role(&self, style: &ParagraphFormat, stored: Element) -> bool {
        if without_keep(style.clone()) != ParagraphFormat::default()
            || !matches!(stored, Element::Scene | Element::Action)
        {
            return false;
        }

        // Older projects could store the built-in format explicitly or use
        // the implicit default. Both used the same zero-spacing paragraph
        // style for Scene and Action, so only the stored role distinguishes them.
        static BUILTIN: std::sync::LazyLock<ScriptFormat> =
            std::sync::LazyLock::new(ScriptFormat::default);
        self == &*BUILTIN || self == former_screenplay()
    }

    pub fn keyboard_element(
        &self,
        kind: Element,
        style: Option<ParagraphFormat>,
    ) -> &ElementFormat {
        if style.is_some_and(|style| self.preserves_legacy_screenplay_role(&style, kind)) {
            former_screenplay().element(kind)
        } else {
            self.element(kind)
        }
    }

    pub fn match_paragraph(&self, style: ParagraphFormat) -> Element {
        self.matching_paragraph_role(style)
            .unwrap_or(Element::GeneralText)
    }

    pub(crate) fn matching_paragraph_role(&self, style: ParagraphFormat) -> Option<Element> {
        let comparable = |geometry| {
            if self.is_custom() {
                comparable_custom_paragraph(geometry)
            } else {
                comparable_explicit_tabs(geometry)
            }
        };
        let style = comparable(style);
        self.ordered_elements()
            .iter()
            .copied()
            .chain(Element::GENERAL)
            .find(|kind| comparable(self.paragraph_format(*kind)) == style)
    }
}

fn role_keep(enabled: bool) -> crate::rich_text::ParagraphKeep {
    use crate::rich_text::ParagraphKeep;
    if enabled {
        ParagraphKeep::Atomic
    } else {
        ParagraphKeep::Off
    }
}

pub(crate) fn comparable_custom_paragraph(geometry: ParagraphFormat) -> ParagraphFormat {
    let mut geometry = comparable_explicit_tabs(geometry);
    geometry.writing_direction = WritingDirection::Natural;
    // RTF carries explicit stops independently of the interval used past them.
    if !geometry.tab_stops.is_empty() || geometry.repeated_tab_stop_twips == Some(720) {
        geometry.repeated_tab_stop_twips = None;
    }
    geometry
}

fn without_keep(mut geometry: ParagraphFormat) -> ParagraphFormat {
    geometry.keep_with_next = crate::rich_text::ParagraphKeep::Off;
    geometry
}

fn comparable_explicit_tabs(geometry: ParagraphFormat) -> ParagraphFormat {
    let mut geometry = without_keep(geometry);
    if let Some(position) = geometry.left_tab_stop_twips.take()
        && geometry.tab_stops.is_empty()
    {
        geometry.tab_stops.push(ParagraphTabStop::left(position));
    }
    geometry
}

/// Paragraph types are stored separately. The item's body owns the script text.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ScriptDocument {
    elements: Vec<Element>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    disabled: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    transcript: bool,
}

impl ScriptDocument {
    pub(crate) fn from_elements(elements: Vec<Element>) -> Self {
        Self {
            elements,
            disabled: false,
            transcript: false,
        }
    }

    pub fn from_body(text: &str) -> Self {
        Self {
            elements: vec![Element::Action; text.split('\n').count()],
            transcript: false,
            disabled: false,
        }
    }

    pub fn kind(&self, paragraph: usize) -> Element {
        let stored = self.elements.get(paragraph).copied().unwrap_or_default();
        match (self.transcript, stored) {
            (true, Element::SpeakerTimeText) => Element::SpeakerTimeText,
            (true, _) => Element::TimeText,
            (false, Element::TimeText | Element::SpeakerTimeText) => Element::Action,
            (false, element) => element,
        }
    }

    pub(crate) fn fountain_role(&self, paragraph: usize) -> Option<Element> {
        self.elements.get(paragraph).map(|_| self.kind(paragraph))
    }

    pub fn enabled(&self) -> bool {
        !self.disabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.disabled = !enabled;
    }

    pub fn match_existing(body: &str, rich: Option<&RichText>, format: &ScriptFormat) -> Self {
        let mut script = Self::from_body(body);
        let mut start = 0;
        if body.is_empty()
            && let Some(first @ Element::Custom(_)) = format.ordered_elements().first()
        {
            script.elements[0] = *first;
        }
        for (row, line) in body.split('\n').enumerate() {
            if !body.is_empty() {
                script.elements[row] = rich
                    .and_then(|rich| rich.paragraph_style_at(start))
                    .or_else(|| {
                        (format.is_custom() && !line.is_empty()).then(ParagraphFormat::default)
                    })
                    .map_or(Element::GeneralText, |style| format.match_paragraph(style));
            }
            start += line.len() + 1;
        }
        script
    }

    pub fn formatted_kind(
        &self,
        row: usize,
        start: usize,
        rich: Option<&RichText>,
        format: &ScriptFormat,
    ) -> Element {
        let stored = self.kind(row);
        if self.transcript {
            return stored;
        }
        let Some(style) = rich.and_then(|rich| rich.paragraph_style_at(start)) else {
            return stored;
        };
        if without_keep(style.clone()) == without_keep(format.paragraph_format(stored))
            || format.preserves_legacy_screenplay_role(&style, stored)
        {
            stored
        } else {
            format.match_paragraph(style)
        }
    }

    pub fn matched_kind(
        &self,
        row: usize,
        start: usize,
        rich: Option<&RichText>,
        format: &ScriptFormat,
    ) -> Element {
        let stored = self.kind(row);
        match rich.and_then(|rich| rich.paragraph_style_at(start)) {
            Some(style)
                if !self.transcript && !format.preserves_legacy_screenplay_role(&style, stored) =>
            {
                format.match_paragraph(style)
            }
            _ => stored,
        }
    }

    pub(crate) fn persist_paragraph_formatting(
        &self,
        body: &str,
        rich: &mut Option<RichText>,
        format: &ScriptFormat,
    ) {
        let mut start = 0;
        for (row, line) in body.split('\n').enumerate() {
            let kind = self.formatted_kind(row, start, rich.as_ref(), format);
            let paragraph = without_keep(format.paragraph_format(kind));
            if paragraph != ParagraphFormat::default() || format.element(kind).italic {
                let rich = rich.get_or_insert_with(RichText::default);
                let authored = rich.paragraph_style_at(start);
                if format.element(kind).italic
                    && authored
                        .as_ref()
                        .is_none_or(|style| without_keep(style.clone()) == paragraph)
                {
                    rich.apply(body, start..start + line.len(), FormatChange::Italic(true));
                }
                if authored.is_none() {
                    rich.apply_paragraph_style(start, paragraph);
                }
            }
            start += line.len() + 1;
        }
    }

    pub fn transcript(&self) -> bool {
        self.transcript
    }

    pub fn set_transcript(&mut self, enabled: bool) {
        self.transcript = enabled;
    }

    pub fn set_kind(&mut self, paragraph: usize, kind: Element, body: &str) -> bool {
        self.elements
            .resize(body.split('\n').count(), Element::Action);
        let Some(value) = self.elements.get_mut(paragraph) else {
            return false;
        };
        if *value == kind {
            return false;
        }
        *value = kind;
        true
    }

    pub fn reconcile(&mut self, before: &str, after: &str, enter: bool, format: &ScriptFormat) {
        self.reconcile_change(before, after, enter.then_some(format));
    }

    pub fn reconcile_text(&mut self, before: &str, after: &str) {
        self.reconcile_change(before, after, None);
    }

    fn reconcile_change(&mut self, before: &str, after: &str, enter_format: Option<&ScriptFormat>) {
        if before == after {
            return;
        }
        let prefix: usize = before
            .chars()
            .zip(after.chars())
            .take_while(|(a, b)| a == b)
            .map(|(ch, _)| ch.len_utf8())
            .sum();
        let suffix: usize = before[prefix..]
            .chars()
            .rev()
            .zip(after[prefix..].chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(ch, _)| ch.len_utf8())
            .sum();

        let paragraph = before[..prefix].bytes().filter(|ch| *ch == b'\n').count();
        let removed = before[prefix..before.len() - suffix]
            .bytes()
            .filter(|ch| *ch == b'\n')
            .count();
        let inserted = after[prefix..after.len() - suffix]
            .bytes()
            .filter(|ch| *ch == b'\n')
            .count();
        self.elements
            .resize(before.split('\n').count(), Element::Action);
        let current = self.kind(paragraph);
        let next = enter_format
            .filter(|_| inserted == 1)
            .map_or(current, |format| format.element(current).enter);
        let removed_end = before.len() - suffix;
        let whole_lines_removed = removed > 0
            && after.len() == prefix + suffix
            && (prefix == 0 || before.as_bytes()[prefix - 1] == b'\n')
            && before.as_bytes()[removed_end - 1] == b'\n';
        let start = paragraph + usize::from(!whole_lines_removed);
        self.elements
            .splice(start..start + removed, std::iter::repeat_n(next, inserted));
    }

    pub fn replace_at(
        &mut self,
        before: &str,
        range: std::ops::Range<usize>,
        inserted: &str,
        next: Element,
    ) {
        let row = before[..range.start]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count();
        let removed = before[range].bytes().filter(|byte| *byte == b'\n').count();
        let added = inserted.bytes().filter(|byte| *byte == b'\n').count();
        self.elements
            .resize(before.split('\n').count(), Element::Action);
        self.elements
            .splice(row + 1..row + 1 + removed, std::iter::repeat_n(next, added));
    }

    pub fn split_at(&self, body: &str, byte: usize) -> Option<(Self, Self)> {
        let (prefix, suffix) = body.split_at_checked(byte)?;
        let row = prefix.bytes().filter(|ch| *ch == b'\n').count();
        let left = (0..=row).map(|index| self.kind(index)).collect();
        let right = suffix
            .split('\n')
            .enumerate()
            .map(|(index, _)| self.kind(row + index))
            .collect();
        Some((
            Self {
                elements: left,
                transcript: self.transcript,
                disabled: self.disabled,
            },
            Self {
                elements: right,
                transcript: self.transcript,
                disabled: self.disabled,
            },
        ))
    }

    pub(crate) fn append_fragment(&mut self, prefix: &str, suffix: &str, script: Option<&Self>) {
        if suffix.is_empty() {
            return;
        }
        let first_row = prefix.bytes().filter(|byte| *byte == b'\n').count();
        self.elements.resize(first_row, Element::Action);
        self.elements.extend(
            suffix
                .split('\n')
                .enumerate()
                .map(|(row, _)| script.map_or(Element::Action, |script| script.kind(row))),
        );
    }

    pub fn character_completions<'a>(&self, body: &'a str, paragraph: usize) -> Vec<&'a str> {
        if self.kind(paragraph) != Element::Character {
            return Vec::new();
        }
        let prefix = body
            .split('\n')
            .nth(paragraph)
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        body.split('\n')
            .enumerate()
            .filter_map(|(index, name)| {
                let name = name.trim();
                let lower = name.to_lowercase();
                (index != paragraph
                    && self.kind(index) == Element::Character
                    && !name.is_empty()
                    && lower != prefix
                    && lower.starts_with(&prefix))
                .then_some(name)
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .take(8)
            .collect()
    }

    pub fn from_fountain(source: &str) -> (Self, String) {
        let (script, body, _) = Self::parse_fountain(source, false);
        (script, body)
    }

    pub(crate) fn import_fountain(source: &str) -> (Self, String, RichText) {
        Self::parse_fountain(source, true)
    }

    fn parse_fountain(source: &str, restore_preservation: bool) -> (Self, String, RichText) {
        let normalized = source.replace("\r\n", "\n").replace('\r', "\n");
        let lines: Vec<_> = normalized.split('\n').collect();
        let mut elements = Vec::with_capacity(lines.len());
        let mut body = String::new();
        let mut dialogue = false;
        let mut preceding_cue = None;
        let mut previous_has_dialogue = false;
        let mut pair = None;
        let mut pairs = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            let trimmed = line.trim();
            let previous_blank = index == 0 || lines[index - 1].trim().is_empty();
            let next_has_text = lines
                .get(index + 1)
                .is_some_and(|line| !line.trim().is_empty());
            let upper = trimmed.to_uppercase();
            let uppercase = upper == trimmed && trimmed.chars().any(char::is_uppercase);
            let forced = ['!', '.', '@', '>'].iter().find_map(|marker| {
                let text = line.strip_prefix(*marker)?;
                let kind = match marker {
                    '!' => Element::Action,
                    '.' if !text.starts_with('.') => Element::Scene,
                    '@' => Element::Character,
                    '>' if !text.ends_with('<') => Element::Transition,
                    _ => return None,
                };
                Some((kind, text.trim_start()))
            });
            let (kind, text) = forced.unwrap_or_else(|| {
                if trimmed.is_empty() {
                    (Element::Action, "")
                } else if previous_blank
                    && ["INT.", "EXT.", "INT./EXT.", "I/E.", "EST."]
                        .iter()
                        .any(|prefix| upper.starts_with(prefix))
                {
                    (Element::Scene, trimmed)
                } else if previous_blank && uppercase && trimmed.ends_with("TO:") {
                    (Element::Transition, trimmed)
                } else if previous_blank && next_has_text && uppercase {
                    (Element::Character, trimmed)
                } else if dialogue && trimmed.starts_with('(') && trimmed.ends_with(')') {
                    (Element::Parenthetical, trimmed)
                } else if dialogue {
                    (Element::Dialogue, line)
                } else {
                    (Element::Action, line)
                }
            });
            dialogue = matches!(
                kind,
                Element::Character | Element::Dialogue | Element::Parenthetical
            );
            elements.push(kind);
            if index > 0 {
                body.push('\n');
            }
            let start = body.len();
            // The text-only API retains carets because it has no place to store preservation.
            let marker = (restore_preservation && kind == Element::Character)
                .then(|| text.trim_end().strip_suffix('^').map(str::trim_end))
                .flatten();
            let text = marker.unwrap_or(text);
            body.push_str(text);
            match kind {
                Element::Character => {
                    if let Some(range) = pair.take().filter(|_| previous_has_dialogue) {
                        pairs.push(range);
                    }
                    if marker.is_some() && previous_has_dialogue {
                        pair = preceding_cue.map(|first| first..start);
                    }
                    preceding_cue = Some(start);
                    previous_has_dialogue = false;
                }
                Element::Dialogue => {
                    previous_has_dialogue = true;
                    if let Some(range) = &mut pair {
                        range.end = body.len();
                    }
                }
                Element::Parenthetical => {}
                _ => {
                    if let Some(range) = pair.take().filter(|_| previous_has_dialogue) {
                        pairs.push(range);
                    }
                    if !trimmed.is_empty() {
                        preceding_cue = None;
                        previous_has_dialogue = false;
                    }
                }
            }
        }
        if let Some(range) = pair.filter(|_| previous_has_dialogue) {
            pairs.push(range);
        }
        let mut rich = RichText::default();
        for range in pairs {
            rich.set_preserved_formatting(&body, range, true);
        }
        (
            Self {
                elements,
                transcript: false,
                disabled: false,
            },
            body,
            rich,
        )
    }

    pub fn to_fountain(&self, body: &str) -> String {
        self.to_fountain_with_preserved(body, &[])
    }

    pub(crate) fn to_fountain_with_preserved(
        &self,
        body: &str,
        preserved: &[Range<usize>],
    ) -> String {
        let roles = crate::ebook::paragraph_starts(body)
            .enumerate()
            .filter_map(|(row, start)| self.fountain_role(row).map(|role| (start, role)));
        let mut markers = dual_dialogue_cues(body, roles, preserved)
            .into_iter()
            .peekable();
        let mut offset = 0;
        let mut output = String::new();
        for (paragraph, line) in body.split('\n').enumerate() {
            let kind = self.kind(paragraph);
            let start = offset;
            offset += line.len() + 1;
            if paragraph > 0 {
                output.push('\n');
                if !line.is_empty()
                    && !output.ends_with("\n\n")
                    && (matches!(
                        kind,
                        Element::Scene | Element::Character | Element::Transition
                    ) || (kind == Element::Action
                        && self.kind(paragraph - 1) != Element::Action))
                {
                    output.push('\n');
                }
            }
            if line.is_empty() {
                continue;
            }
            match kind {
                Element::Scene => {
                    output.push('.');
                    output.push_str(line);
                }
                Element::Action | Element::Shot => {
                    output.push('!');
                    output.push_str(line);
                }
                Element::Character => {
                    output.push('@');
                    output.push_str(line);
                    if markers.next_if_eq(&start).is_some() {
                        output.push_str(" ^");
                    }
                }
                Element::Transition => {
                    output.push('>');
                    output.push_str(line);
                }
                Element::Parenthetical if !(line.starts_with('(') && line.ends_with(')')) => {
                    output.push('(');
                    output.push_str(line);
                    output.push(')');
                }
                _ => output.push_str(line),
            }
        }
        output
    }
}

pub(crate) fn dual_dialogue_cues(
    text: &str,
    roles: impl IntoIterator<Item = (usize, Element)>,
    preserved: &[Range<usize>],
) -> Vec<usize> {
    let mut markers = Vec::new();
    let mut ranges = preserved.iter().peekable();
    let mut active = false;
    let mut roles = roles.into_iter().peekable();
    let mut offset = 0;
    for line in text.split('\n') {
        let start = offset;
        offset += line.len() + 1;
        while ranges.peek().is_some_and(|range| range.end <= start) {
            ranges.next();
            active = false;
        }
        let Some(range) = ranges.peek() else {
            break;
        };
        if !range.contains(&start) {
            continue;
        }
        let mut role = None;
        while let Some((point, element)) = roles.next_if(|(point, _)| *point <= start) {
            if point == start {
                role = Some(element);
            }
        }
        if range.start == start {
            active = role == Some(Element::Character) && !line.trim().is_empty();
        } else if active {
            match role {
                Some(Element::Character) if !line.trim().is_empty() => markers.push(start),
                Some(Element::Dialogue | Element::Parenthetical) | None => {}
                _ if line.is_empty() => {}
                _ => active = false,
            }
        }
    }
    markers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_playback_tokens_preserve_malformed_and_unrelated_placeholders() {
        let template = "<$mediaPlaybackTimes> {timeout} <$mediaPlaybackTime:> {time";
        assert_eq!(expand_transcript_tab(template, Some(65.4), ""), template);
        assert_eq!(expand_transcript_tab(template, None, ""), template);
        assert_eq!(
            expand_transcript_tab("{timeout} <$mediaPlaybackTime>!", Some(65.4), "mm:ss.SSS"),
            "{timeout} 01:05.400!"
        );
        assert_eq!(expand_transcript_tab("{time", Some(65.4), ""), "{time");
        assert_eq!(
            expand_transcript_tab("{time:<mm:ss>}", Some(65.4), ""),
            "<01:05>"
        );
        assert_eq!(
            expand_transcript_tab("{time:}", Some(65.4), "mm:ss"),
            "00:01:05"
        );
        assert_eq!(
            expand_transcript_tab(":[<$mediaPlaybackTime:HH:mm:ss.SSS>] ", None, ""),
            "\t"
        );
        assert_eq!(
            expand_transcript_tab("É <$mediaPlaybackTime:HH:mm:ss>", None, ""),
            "É ??"
        );
    }

    #[test]
    fn transcription_settings_decode_legacy_screenplay_and_reopen_transcript() {
        let mut legacy_format = serde_json::to_value(ScriptFormat::default()).unwrap();
        let fields = legacy_format.as_object_mut().unwrap();
        fields.remove("transcript_elements");
        fields.remove("transcript_tabs");
        let format: ScriptFormat = serde_json::from_value(legacy_format).unwrap();
        assert_eq!(format, ScriptFormat::default());
        let mut document: ScriptDocument =
            serde_json::from_str(r#"{"elements":["scene","action"]}"#).unwrap();
        assert_eq!(document.kind(0), Element::Scene);
        document.set_transcript(true);
        assert!(document.set_kind(1, Element::SpeakerTimeText, "Hall\nÉva"));
        let reopened: ScriptDocument =
            serde_json::from_str(&serde_json::to_string(&document).unwrap()).unwrap();
        assert!(reopened.transcript());
        assert_eq!(reopened.kind(0), Element::TimeText);
        assert_eq!(reopened.kind(1), Element::SpeakerTimeText);
    }

    #[test]
    fn scriptwriting_a01_advance_applies_configured_kind_and_format() {
        let mut format = ScriptFormat::default();
        format.element_mut(Element::Scene).enter = Element::Character;
        format.element_mut(Element::Character).indent = 18;
        let before = "INT. CAFÉ — DAY";
        let after = format!("{before}\n");
        let mut document = ScriptDocument::from_body(before);
        assert!(document.set_kind(0, Element::Scene, before));
        document.reconcile(before, &after, true, &format);
        assert_eq!(document.kind(1), Element::Character);
        assert_eq!(format.element(document.kind(1)).indent, 18);
        let encoded = serde_json::to_vec(&(document, format)).unwrap();
        let (document, format): (ScriptDocument, ScriptFormat) =
            serde_json::from_slice(&encoded).unwrap();
        assert_eq!(document.kind(0), Element::Scene);
        assert_eq!(format.element(document.kind(1)).indent, 18);
    }

    #[test]
    fn fountain_import_and_export_keep_dialogue_and_character_completions() {
        let input = "INT. ROOM - DAY\r\n\r\n@RILEY\r\n(quietly)\r\nHello.\r\n\r\n@RI";
        let (document, body) = ScriptDocument::from_fountain(input);
        assert_eq!(document.kind(0), Element::Scene);
        assert_eq!(document.kind(3), Element::Parenthetical);
        assert_eq!(document.kind(4), Element::Dialogue);
        assert_eq!(document.character_completions(&body, 6), ["RILEY"]);
        let (reopened, text) = ScriptDocument::from_fountain(&document.to_fountain(&body));
        assert_eq!(reopened, document);
        assert_eq!(text, body);
    }

    #[test]
    fn splitting_typed_paragraph_keeps_type_on_both_sides() {
        let (document, body) = ScriptDocument::from_fountain(".SCENE\n\n@NAME\nDialogué.");
        let split = body.find("gué").unwrap();
        let (left, right) = document.split_at(&body, split).unwrap();
        assert_eq!(left.kind(3), Element::Dialogue);
        assert_eq!(right.kind(0), Element::Dialogue);
        assert!(
            document
                .split_at(&body, body.find('é').unwrap() + 1)
                .is_none()
        );
    }

    #[test]
    fn unicode_paste_and_paragraph_deletion_preserve_unaffected_kinds() {
        let before = "é\n😀\nfin";
        let mut document = ScriptDocument::from_body(before);
        document.set_kind(2, Element::Transition, before);
        let after = "é\nλ\n😀\nfin";
        document.reconcile(before, after, false, &ScriptFormat::default());
        assert_eq!(document.kind(3), Element::Transition);
        document.reconcile(after, "é\nfin", false, &ScriptFormat::default());
        assert_eq!(document.kind(1), Element::Transition);
    }
}
