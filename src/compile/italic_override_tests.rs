use super::*;
use crate::{
    metadata::Choice,
    project::Kind,
    rich_text::{CharacterFormat, FormatChange, RichText, StyleKind, TextColor},
};

const FOUR_RUNS: &str = "UPRIGHT ITALIC BOLD BOLDITALIC";
const SOURCE_CONTROLS: [&str; 4] = ["", r"\i", r"\b", r"\b\i"];
const REVERSED_CONTROLS: [&str; 4] = [r"\i", "", r"\b\i", r"\b"];
const MARKERS: [&str; 4] = ["UPRIGHT", "ITALIC", "BOLD", "BOLDITALIC"];

struct Fixture(std::path::PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("scribbler-cio-{}", Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self, name: &str) -> std::path::PathBuf {
        self.0.join(name)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn marker_range(text: &str, marker: &str) -> Range<usize> {
    let start = text.find(marker).unwrap();
    start..start + marker.len()
}

fn manuscript(text: &str) -> (Project, Uuid) {
    let mut project = Project::new("Compile italic override");
    let section_type = Choice::new("Assigned");
    let id = section_type.id;
    project.metadata.sections.push(section_type);
    let item = &mut project.items[0].children[0];
    item.text = text.into();
    item.metadata.section = Some(id);
    (project, id)
}

fn four_runs() -> (Project, Uuid) {
    let (mut project, id) = manuscript(FOUR_RUNS);
    let item = &mut project.items[0].children[0];
    let mut rich = RichText::default();
    for (marker, change) in [
        ("ITALIC", FormatChange::Italic(true)),
        ("BOLD", FormatChange::Bold(true)),
        ("BOLDITALIC", FormatChange::Bold(true)),
        ("BOLDITALIC", FormatChange::Italic(true)),
    ] {
        rich.apply(&item.text, marker_range(&item.text, marker), change);
    }
    item.rich_text = Some(rich);
    (project, id)
}

fn layout(family: &str, active: bool, italic: bool) -> CustomSectionLayout {
    let mut layout = CustomSectionLayout::new("Main Text".into());
    layout.override_text_and_notes = active;
    layout.main_text_sample.italic = italic;
    layout.main_text_sample.font = Some(FontFormat {
        family: family.into(),
        half_points: 24,
    });
    layout
}

fn settings(
    draft: CustomFormat,
    assignments: &[(Uuid, Uuid)],
    format: CompileFormat,
) -> CompileSettings {
    let mut settings = CompileSettings {
        format,
        ..CompileSettings::default()
    };
    let key = settings
        .store_custom_format(None, CustomFormatScope::Project, draft)
        .unwrap();
    assert!(settings.select_custom_format(key));
    for &(section, layout) in assignments {
        settings.set_section_type_layout(section, Some(SectionLayout::Custom(layout)));
    }
    assert_eq!(settings.overview_font_family, None);
    settings
}

fn draft(layouts: Vec<CustomSectionLayout>) -> CustomFormat {
    let mut draft = CustomFormat::new(
        "Italic override".into(),
        CompilePreset::Default,
        &CompileSettings::default(),
    );
    draft.section_layouts = layouts;
    draft
}

fn sections(project: &Project) -> impl Iterator<Item = CompileSection<'_>> {
    project.items[0].children.iter().map(|item| CompileSection {
        item,
        role: CompileSectionRole::MainText,
    })
}

fn export_rtf(
    settings: &CompileSettings,
    project: &Project,
    fixture: &Fixture,
    name: &str,
) -> String {
    let path = fixture.path(name);
    settings
        .export_rtf_with_author_defaults(project, sections(project), "Italic override", None, &path)
        .unwrap();
    std::fs::read_to_string(path).unwrap()
}

fn assert_runs(rtf: &str, controls: [&str; 4], sample_font: bool) {
    let mut previous = 0;
    for (marker, controls) in MARKERS.into_iter().zip(controls) {
        let prefix = if sample_font { r"\f1\fs24" } else { "" };
        let run = if prefix.is_empty() && controls.is_empty() {
            marker.to_owned()
        } else {
            format!(r"{{{prefix}{controls} {marker}")
        };
        let offset = rtf[previous..]
            .find(&run)
            .unwrap_or_else(|| panic!("Missing {run:?} after offset {previous} in {rtf}"));
        previous += offset + run.len();
        assert!(rtf[previous..].starts_with([' ', '}']), "{rtf}");
    }
}

#[test]
fn cio_t01_rtf_emphasis_matrix_and_independent_layout() {
    let fixture = Fixture::new();
    let (mut project, id) = four_runs();
    let second_type = Choice::new("Independent");
    let second_id = second_type.id;
    project.metadata.sections.push(second_type);
    let mut comparison = Item::new("Comparison", Kind::Text);
    comparison.text = "UNTOUCHED".into();
    comparison.metadata.section = Some(second_id);
    let mut rich = RichText::default();
    rich.apply(&comparison.text, 0..9, FormatChange::Italic(true));
    comparison.rich_text = Some(rich);
    project.items[0].children.push(comparison);
    let source = project.items.clone();
    let second = layout("Arial", true, false);
    for (name, active, italic, controls) in [
        ("off.rtf", false, true, SOURCE_CONTROLS),
        ("upright.rtf", true, false, SOURCE_CONTROLS),
        ("italic.rtf", true, true, REVERSED_CONTROLS),
    ] {
        let first = layout("Arial", active, italic);
        let assignments = [(id, first.id), (second_id, second.id)];
        let settings = settings(
            draft(vec![first, second.clone()]),
            &assignments,
            CompileFormat::Rtf,
        );
        let rtf = export_rtf(&settings, &project, &fixture, name);
        assert_runs(&rtf, controls, active);
        assert!(rtf.contains(r"\f1\fs24\i UNTOUCHED}"), "{rtf}");
        assert!(rtf.find("BOLDITALIC").unwrap() < rtf.find("UNTOUCHED").unwrap());
        assert_eq!(project.items, source);
    }
}

#[test]
fn cio_t02_preserves_color_named_styles_and_protected_runs() {
    let fixture = Fixture::new();
    let (mut project, id) = manuscript("DIRECT STYLED PROTECTED");
    let style = project.formatting.save_style(
        "Recognizable style",
        StyleKind::Character,
        CharacterFormat {
            italic: true,
            underline: true,
            ..CharacterFormat::default()
        },
    );
    let item = &mut project.items[0].children[0];
    let mut rich = RichText::default();
    let direct = marker_range(&item.text, "DIRECT");
    let protected = marker_range(&item.text, "PROTECTED");
    let color = TextColor::rgb(10, 20, 30);
    rich.apply(&item.text, direct.clone(), FormatChange::Italic(true));
    rich.apply(&item.text, direct, FormatChange::Foreground(Some(color)));
    assert!(project.formatting.apply_style(
        style,
        &mut rich,
        &item.text,
        marker_range(&item.text, "STYLED")
    ));
    rich.apply(&item.text, protected.clone(), FormatChange::Italic(true));
    assert!(rich.set_preserved_formatting(&item.text, protected, true));
    item.rich_text = Some(rich);
    for (name, italic, direct_controls) in [
        ("control.rtf", false, r"\i\cf1"),
        ("reversed.rtf", true, r"\cf1"),
    ] {
        let layout = layout("Arial", true, italic);
        let assignment = [(id, layout.id)];
        let settings = settings(draft(vec![layout]), &assignment, CompileFormat::Rtf);
        let rtf = export_rtf(&settings, &project, &fixture, name);
        for expected in [
            format!(r"{{\f1\fs24{direct_controls} DIRECT}}"),
            r"\red10\green20\blue30;".into(),
            r"{\f1\fs24\i\ul STYLED}".into(),
            r"{\i PROTECTED}".into(),
        ] {
            assert!(rtf.contains(&expected), "Missing {expected:?} in {rtf}");
        }
    }
}

#[test]
fn cio_t03_saved_inactive_sample_survives_reopen_and_plain_export() {
    let fixture = Fixture::new();
    let (project, id) = four_runs();
    let layout = layout("Arial", false, true);
    let assignment = [(id, layout.id)];
    let mut draft = draft(vec![layout]);
    for (name, active, expected) in [
        ("saved-off.rtf", false, SOURCE_CONTROLS),
        ("saved-on.rtf", true, REVERSED_CONTROLS),
    ] {
        draft.section_layouts[0].override_text_and_notes = active;
        let path = fixture.path("sample.scribbler-format");
        draft.write(&path).unwrap();
        draft = CustomFormat::read(&path).unwrap();
        let layout = &draft.section_layouts[0];
        assert_eq!(layout.override_text_and_notes, active);
        assert!(layout.main_text_sample.italic);
        let rtf_settings = settings(draft.clone(), &assignment, CompileFormat::Rtf);
        assert_runs(
            &export_rtf(&rtf_settings, &project, &fixture, name),
            expected,
            active,
        );
    }
    let plain = settings(draft, &assignment, CompileFormat::PlainText);
    let path = fixture.path("output.txt");
    plain
        .renderer(&project, "Italic override")
        .export_plain_text(&sections(&project).collect::<Vec<_>>(), &path)
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(path)
            .unwrap()
            .trim_end_matches('\n'),
        FOUR_RUNS
    );
}

#[test]
fn cio_t04_rtf_leaves_unavailable_faces_to_the_reader() {
    let fixture = Fixture::new();
    let (project, id) = four_runs();
    let source = project.items.clone();
    for (name, family) in [("limited.rtf", "Impact"), ("retry.rtf", "Arial")] {
        let layout = layout(family, true, true);
        let assignment = [(id, layout.id)];
        let settings = settings(draft(vec![layout]), &assignment, CompileFormat::Rtf);
        let rtf = export_rtf(&settings, &project, &fixture, name);
        assert!(rtf.contains(&format!(" {family};")), "{rtf}");
        assert_runs(&rtf, REVERSED_CONTROLS, true);
        assert_eq!(project.items, source);
    }
}
