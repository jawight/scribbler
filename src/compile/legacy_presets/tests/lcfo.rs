use super::*;
use crate::{
    compile::LayoutFormattingSample,
    metadata::Choice,
    project::Kind,
    rich_text::{
        CharacterFormat, FontFormat, FormatChange, ParagraphAlignment, ParagraphFormat, RichText,
        StyleKind, TextColor,
    },
};

const MAIN: &[u8] = include_bytes!("lcfo/main-text.typedstream");
const NOTES: &[u8] = include_bytes!("lcfo/notes.typedstream");
const RECOLORED_NOTES: &[u8] = include_bytes!("lcfo/recolored-notes.typedstream");
const MAIN_COLOR: TextColor = TextColor::rgb(82, 25, 60);
const NOTES_COLOR: TextColor = TextColor::rgb(32, 96, 191);
const INLINE_COLOR: TextColor = TextColor::rgb(10, 20, 30);
const MAIN_KEY: &str = "SCRTextAttributesKey";
const NOTES_KEY: &str = "SCRNotesAttributesKey";

fn sample_row(notes: Option<Vec<u8>>) -> Value {
    let mut row = vec![
        ("SCRIncludeTextKey", true.into()),
        ("SCRIncludeNotesKey", true.into()),
        (MAIN_KEY, Value::Data(MAIN.to_owned())),
    ];
    if let Some(notes) = notes {
        row.push((NOTES_KEY, Value::Data(notes)));
    }
    formatting_row(&row)
}

fn sample_preset(
    path: &Path,
    master: Option<Value>,
    font_only: Option<Value>,
    notes: Option<Vec<u8>>,
) {
    let mut entries = LAYOUT_FAMILIES
        .map(|(key, _)| (key, Value::Array(vec![sample_row(notes.clone())])))
        .to_vec();
    entries.extend(master.map(|value| (FORMATTING_OVERRIDE, value)));
    entries.extend(font_only.map(|value| (FONT_ONLY, value)));
    write_preset(path, &entries, true);
}

fn read_sample_format(path: &Path, notes: &[u8]) -> CustomFormat {
    sample_preset(
        path,
        Some(true.into()),
        Some(true.into()),
        Some(notes.to_vec()),
    );
    CustomFormat::read_legacy_preset(path).unwrap()
}

#[test]
fn lcfo_t01_import_matrix_and_reopen() {
    let fixture = Fixture::new();
    for master in [None, Some(false), Some(true)] {
        for font_only in [None, Some(false), Some(true)] {
            let preset = fixture.path("Preset.plist");
            sample_preset(
                &preset,
                master.map(Value::Boolean),
                font_only.map(Value::Boolean),
                None,
            );
            let draft = CustomFormat::read_legacy_preset(&preset).unwrap();
            assert_eq!(draft.section_layouts.len(), 3);
            let expected = master == Some(true) && font_only != Some(true);
            assert!(
                draft
                    .section_layouts
                    .iter()
                    .all(|layout| layout.override_text_and_notes == expected)
            );
            assert!(
                draft
                    .legacy_options
                    .as_ref()
                    .unwrap()
                    .unsupported
                    .is_empty()
            );
            let saved = fixture.path("reopened.scribbler-format");
            draft.write(&saved).unwrap();
            assert_eq!(CustomFormat::read(&saved).unwrap(), draft);
        }
    }
    let empty = fixture.path("Empty.plist");
    write_preset(&empty, &[(FORMATTING_OVERRIDE, true.into())], false);
    assert!(
        CustomFormat::read_legacy_preset(&empty)
            .unwrap()
            .section_layouts
            .is_empty()
    );
}

#[test]
fn lcfo_t02_independent_samples_cancel_and_save() {
    let old_sample: LayoutFormattingSample =
        serde_json::from_str(r#"{"font":{"family":"Georgia","half_points":24}}"#).unwrap();
    assert_eq!(old_sample.font.unwrap().half_points, 24);
    assert!(!old_sample.bold && !old_sample.italic);
    assert_eq!(old_sample.foreground, None);
    let fixture = Fixture::new();
    let preset = fixture.path("Samples.plist");
    write_preset(
        &preset,
        &[
            (FORMATTING_OVERRIDE, true.into()),
            (FONT_ONLY, true.into()),
            (
                LAYOUT_FAMILIES[2].0,
                Value::Array(vec![sample_row(Some(NOTES.to_vec())), sample_row(None)]),
            ),
        ],
        false,
    );
    let before = fs::read(&preset).unwrap();
    let mut settings = CompileSettings::default();
    let existing = CustomFormat::new("Existing".into(), CompilePreset::Default, &settings);
    let key = settings
        .store_custom_format(None, CustomFormatScope::Project, existing)
        .unwrap();
    assert!(settings.select_custom_format(key));
    let previous = settings.clone();
    let mut draft = CustomFormat::read_legacy_preset(&preset).unwrap();
    let [both, main] = draft.section_layouts.as_slice() else {
        panic!()
    };
    assert!(!both.override_text_and_notes && !main.override_text_and_notes);
    assert_samples(both, MAIN_COLOR);
    assert_eq!(main.main_text_sample, both.main_text_sample);
    assert_eq!(main.notes_sample, LayoutFormattingSample::default());
    drop(draft);
    assert_eq!(settings, previous);
    assert_eq!(fs::read(&preset).unwrap(), before);
    draft = CustomFormat::read_legacy_preset(&preset).unwrap();
    let edited = &mut draft.section_layouts[0].notes_sample;
    edited.font.as_mut().unwrap().half_points = 28;
    edited.bold = true;
    edited.italic = false;
    edited.foreground = Some(TextColor::rgb(100, 150, 200));
    settings
        .store_custom_format(None, CustomFormatScope::Project, draft.clone())
        .unwrap();
    let mut project = Project::new("Samples");
    project.compile_settings = Some(settings);
    let saved = fixture.path("project.scribbler");
    project.write(&saved).unwrap();
    let reopened = Project::read(saved).unwrap().compile_settings.unwrap();
    let reopened_draft = reopened
        .custom_formats(CustomFormatScope::Project)
        .find(|format| format.id == draft.id)
        .unwrap();
    assert_eq!(reopened_draft, &draft);
    let layout = &reopened_draft.section_layouts[0];
    assert!(!layout.override_text_and_notes);
    assert!(layout.main_text_sample.bold && !layout.main_text_sample.italic);
    assert_eq!(layout.main_text_sample.foreground, Some(MAIN_COLOR));
    assert!(layout.notes_sample.bold && !layout.notes_sample.italic);
    assert_eq!(
        layout.notes_sample.foreground,
        Some(TextColor::rgb(100, 150, 200))
    );
    assert_eq!(reopened.custom_format(), Some(key));
    assert_eq!(fs::read(&preset).unwrap(), before);
}

fn assert_samples(layout: &CustomSectionLayout, notes_color: TextColor) {
    let main = layout.main_text_sample.font.as_ref().unwrap();
    let notes = layout.notes_sample.font.as_ref().unwrap();
    assert_ne!(main.family, notes.family);
    assert!(layout.main_text_sample.bold && !layout.main_text_sample.italic);
    assert!(layout.notes_sample.italic && !layout.notes_sample.bold);
    assert_eq!(layout.main_text_sample.foreground, Some(MAIN_COLOR));
    assert_eq!(layout.notes_sample.foreground, Some(notes_color));
    assert_eq!((main.half_points, notes.half_points), (34, 22));
    assert_eq!(
        layout.main_text_sample.paragraph.alignment,
        ParagraphAlignment::Left
    );
    assert_eq!(
        layout.notes_sample.paragraph.alignment,
        ParagraphAlignment::Right
    );
    assert_eq!(
        layout.main_text_sample.paragraph.first_line_offset_twips,
        360
    );
}

fn formatted_project() -> (Project, Uuid) {
    let mut project = Project::new("Samples");
    let type_choice = Choice::new("Assigned");
    let id = type_choice.id;
    project.metadata.sections.push(type_choice);
    let style = project.formatting.save_style(
        "Sample style",
        StyleKind::Character,
        CharacterFormat {
            italic: true,
            ..CharacterFormat::default()
        },
    );
    let item = &mut project.items[0].children[0];
    assert_eq!(item.kind, Kind::Text);
    item.metadata.section = Some(id);
    item.text = "MAIN MARKER\nSTYLED MARKER\nINLINE MARKER".to_owned();
    item.notes = Some("NOTES MARKER".to_owned());
    let mut rich = RichText::default();
    for (range, half_points) in [(0..12, 40), (12..25, 48)] {
        rich.apply_font(
            &item.text,
            range,
            FontFormat {
                family: "Georgia".into(),
                half_points,
            },
        );
    }
    rich.apply_paragraph_style(
        0,
        ParagraphFormat {
            alignment: ParagraphAlignment::Center,
            ..ParagraphFormat::default()
        },
    );
    rich.apply_paragraph_style(
        12,
        ParagraphFormat {
            alignment: ParagraphAlignment::Justified,
            ..ParagraphFormat::default()
        },
    );
    assert!(
        project
            .formatting
            .apply_style(style, &mut rich, &item.text, 12..25)
    );
    let inline = item.text.find("INLINE").unwrap()..item.text.len();
    rich.apply(&item.text, inline.clone(), FormatChange::Italic(true));
    rich.apply(
        &item.text,
        inline,
        FormatChange::Foreground(Some(INLINE_COLOR)),
    );
    item.rich_text = Some(rich);
    (project, id)
}

fn selected(
    draft: CustomFormat,
    format: CompileFormat,
    section_type: Uuid,
) -> (CompileSettings, crate::compile::CustomFormatKey) {
    let mut settings = CompileSettings {
        format,
        ..CompileSettings::default()
    };
    let assignment = SectionLayout::Custom(draft.section_layouts[2].id);
    let key = settings
        .store_custom_format(None, CustomFormatScope::Project, draft)
        .unwrap();
    assert!(settings.select_custom_format(key));
    settings.set_section_type_layout(section_type, Some(assignment));
    settings.suppress_section_subtitles = true;
    (settings, key)
}

fn rich_export(
    settings: &CompileSettings,
    project: &Project,
    fixture: &Fixture,
    name: &str,
) -> String {
    let file = fixture.path(name);
    settings
        .export_rtf_with_author_defaults(
            project,
            [section(&project.items[0].children[0])].into_iter(),
            "Samples",
            None,
            &file,
        )
        .unwrap();
    fs::read_to_string(file).unwrap()
}

#[test]
fn lcfo_t03_layout_assignment_and_override_activation() {
    let fixture = Fixture::new();
    let draft = read_sample_format(&fixture.path("Sample.plist"), RECOLORED_NOTES);
    let (mut project, section_type) = formatted_project();
    let (mut settings, key) = selected(draft.clone(), CompileFormat::Rtf, section_type);
    let off = rich_export(&settings, &project, &fixture, "off.rtf");
    for marker in [
        "Georgia",
        "\\fs40",
        "\\fs48",
        "\\qc",
        "\\qj",
        r"\i STYLED MARKER",
        r"\i\cf1 INLINE MARKER",
        r"\red10\green20\blue30;",
        "MAIN MARKER",
        "NOTES MARKER",
    ] {
        assert!(off.contains(marker), "Missing {marker:?} in {off}");
    }
    let updated = |settings: &mut CompileSettings, active: bool| {
        let mut draft = draft.clone();
        draft.section_layouts[2].override_text_and_notes = active;
        settings
            .store_custom_format(Some(key), CustomFormatScope::Project, draft)
            .unwrap();
        settings.normalize_custom_selection();
        settings.suppress_section_subtitles = true;
    };
    updated(&mut settings, true);
    let on = rich_export(&settings, &project, &fixture, "on.rtf");
    let samples = &draft.section_layouts[2];
    for marker in [
        samples
            .main_text_sample
            .font
            .as_ref()
            .unwrap()
            .family
            .as_str(),
        samples.notes_sample.font.as_ref().unwrap().family.as_str(),
        r"\fs34\b\cf3 MAIN MARKER",
        r"\fs22\i\cf2 NOTES MARKER",
        r"\b\i\cf1 INLINE MARKER",
        r"\red10\green20\blue30;\red32\green96\blue191;\red82\green25\blue60;",
        "\\qr",
        r"\i STYLED MARKER",
    ] {
        assert!(on.contains(marker), "Missing {marker:?} in {on}");
    }
    assert!(!on.contains("Georgia"));
    project.compile_settings = Some(settings);
    let saved = fixture.path("project.scribbler");
    project.write(&saved).unwrap();
    let reopened = Project::read(saved).unwrap();
    let mut settings = reopened.compile_settings.clone().unwrap();
    assert!(settings.custom_section_layouts()[2].override_text_and_notes);
    updated(&mut settings, false);
    assert_eq!(
        rich_export(&settings, &reopened, &fixture, "restored.rtf"),
        off
    );
    assert_samples(&settings.custom_section_layouts()[2], NOTES_COLOR);
    assert_eq!(project.items, reopened.items);
}

#[test]
fn lcfo_sample_traits_survive_html_and_paged_rendering_with_opening_words() {
    let fixture = Fixture::new();
    let mut draft = read_sample_format(&fixture.path("Sample.plist"), RECOLORED_NOTES);
    let layout = &mut draft.section_layouts[2];
    layout.override_text_and_notes = true;
    layout.opening_word_count = 2;
    layout.opening_words_small_caps = true;
    layout.opening_words_without_break = true;
    let (project, section_type) = formatted_project();
    let item = &project.items[0].children[0];
    draft.set_output_supported(CompileFormat::WebPage, true);
    let (mut settings, _) = selected(draft.clone(), CompileFormat::WebPage, section_type);
    settings.web_page.css = crate::compile::WebPageCss::Inline;
    let path = fixture.path("output.html");
    settings
        .prepare_web_page(&project, [section(item)].into_iter(), "Samples", None)
        .unwrap()
        .publish(&path, None)
        .unwrap();
    let html = fs::read_to_string(path).unwrap();
    assert!(html.contains(r#"color:#52193c;"#), "{html}");
    assert!(
        html.contains(r#"font-variant:small-caps;"><strong>MAIN MARKER</strong>"#),
        "{html}"
    );
    assert!(
        html.contains(r#"color:#2060bf;"><em>NOTES MARKER</em>"#),
        "{html}"
    );
    assert!(html.contains(r#"color:#0a141e;"#), "{html}");

    for route in [CompileFormat::Print, CompileFormat::Pdf] {
        draft.set_output_supported(route, true);
        let (settings, _) = selected(draft.clone(), route, section_type);
        let mut renderer = settings.renderer(&project, "Samples");
        let sections = renderer.render_sections(&[section(item)]);
        let text = &sections[0];
        let assertions = [
            ("MAIN MARKER", true, false, false, Some(MAIN_COLOR)),
            ("NOTES MARKER", false, true, false, Some(NOTES_COLOR)),
            ("INLINE MARKER", true, true, false, Some(INLINE_COLOR)),
            ("STYLED MARKER", false, true, false, None),
        ];
        for (marker, bold, italic, small_caps, color) in assertions {
            let offset = text.find(marker).unwrap();
            let span = renderer
                .page_formats()
                .iter()
                .find(|span| span.range.contains(&offset))
                .unwrap();
            assert_eq!(
                (
                    span.format.bold,
                    span.format.italic,
                    span.format.small_caps,
                    span.format.foreground
                ),
                (bold, italic, small_caps, color),
                "{route:?}: {marker}"
            );
        }
    }
}

#[test]
fn lcfo_t04_overview_family_and_plain_text() {
    let fixture = Fixture::new();
    let draft = read_sample_format(&fixture.path("Sample.plist"), NOTES);
    let (project, section_type) = formatted_project();
    let (mut settings, _) = selected(draft.clone(), CompileFormat::Rtf, section_type);
    let baseline = rich_export(&settings, &project, &fixture, "baseline.rtf");
    settings.overview_font_family = Some("Helvetica".into());
    let overview = rich_export(&settings, &project, &fixture, "overview.rtf");
    assert!(!overview.contains("Georgia"));
    for marker in [
        "Helvetica",
        "\\fs40",
        "\\fs48",
        "\\qc",
        "\\qj",
        "\\fs24 NOTES MARKER",
    ] {
        assert!(
            overview.contains(marker),
            "Missing {marker:?} in {overview}"
        );
    }
    settings.overview_font_family = None;
    assert_eq!(
        rich_export(&settings, &project, &fixture, "restored.rtf"),
        baseline
    );
    let (mut plain, _) = selected(draft, CompileFormat::PlainText, section_type);
    let path = fixture.path("output.txt");
    let export = |settings: &CompileSettings| {
        settings
            .renderer(&project, "Samples")
            .export_plain_text(&[section(&project.items[0].children[0])], &path)
            .unwrap();
        fs::read_to_string(&path).unwrap()
    };
    let expected = export(&plain);
    plain.overview_font_family = Some("Helvetica".into());
    let actual = export(&plain);
    assert_eq!(actual, expected);
    assert!(actual.find("NOTES MARKER").unwrap() < actual.find("MAIN MARKER").unwrap());
    assert!(!actual.contains("Helvetica"));
}

#[test]
fn lcfo_t05_malformed_values_leave_reviewable_draft() {
    let fixture = Fixture::new();
    let preset = fixture.path("Review.plist");
    for (master, font_only, warning) in [
        ("invalid".into(), false.into(), FORMATTING_OVERRIDE),
        (true.into(), "invalid".into(), FONT_ONLY),
    ] {
        sample_preset(
            &preset,
            Some(master),
            Some(font_only),
            Some(NOTES.to_owned()),
        );
        let draft = CustomFormat::read_legacy_preset(&preset).unwrap();
        assert!(
            draft
                .section_layouts
                .iter()
                .all(|layout| !layout.override_text_and_notes)
        );
        assert_eq!(draft.legacy_options.unwrap().unsupported, [warning]);
    }
    write_preset(
        &preset,
        &[
            (FORMATTING_OVERRIDE, true.into()),
            (
                LAYOUT_FAMILIES[2].0,
                Value::Array(vec![
                    sample_row(Some(NOTES[..150].to_vec())),
                    sample_row(Some(NOTES.to_vec())),
                ]),
            ),
        ],
        true,
    );
    let source = fs::read(&preset).unwrap();
    let (mut project, _) = formatted_project();
    let manuscript = project.items.clone();
    let mut settings = CompileSettings::default();
    let before = settings.clone();
    let draft = CustomFormat::read_legacy_preset(&preset).unwrap();
    assert_eq!(
        draft.legacy_options.as_ref().unwrap().unsupported,
        ["Text (Level 1): SCRNotesAttributesKey"]
    );
    assert!(draft.section_layouts[0].override_text_and_notes);
    assert_eq!(
        draft.section_layouts[0].notes_sample,
        LayoutFormattingSample::default()
    );
    assert_eq!(
        draft.section_layouts[0].main_text_sample,
        draft.section_layouts[1].main_text_sample
    );
    assert_samples(&draft.section_layouts[1], MAIN_COLOR);
    drop(draft);
    assert_eq!(settings, before);
    let draft = CustomFormat::read_legacy_preset(&preset).unwrap();
    settings
        .store_custom_format(None, CustomFormatScope::Project, draft.clone())
        .unwrap();
    project.compile_settings = Some(settings);
    let saved = fixture.path("project.scribbler");
    project.write(&saved).unwrap();
    let reopened = Project::read(saved).unwrap();
    assert_eq!(reopened.items, manuscript);
    assert_eq!(
        reopened
            .compile_settings
            .unwrap()
            .custom_formats(CustomFormatScope::Project)
            .next(),
        Some(&draft)
    );
    assert_eq!(fs::read(&preset).unwrap(), source);

    for end in 0..MAIN.len() {
        assert!(super::super::attributes::decode(&MAIN[..end]).is_none());
    }
    let mut unsupported_color = NOTES.to_vec();
    // First calibrated RGB component follows its float marker.
    assert_eq!(unsupported_color[0x68], 0x83);
    unsupported_color[0x69..0x6d].copy_from_slice(&2.0_f32.to_le_bytes());
    assert!(super::super::attributes::decode(&unsupported_color).is_none());
    let malformed = fixture.path("Invalid.plist");
    write_preset(&malformed, &[(LAYOUT_FAMILIES[0].0, true.into())], true);
    assert_eq!(
        CustomFormat::read_legacy_preset(&malformed)
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );
}
