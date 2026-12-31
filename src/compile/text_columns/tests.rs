use super::*;
use crate::{
    compile::{
        CompilePreset, CompileSettings, CustomFormat, CustomFormatScope, LegacyCompileArchive,
        SectionLayout,
    },
    project::{Item, Project},
};
use plist::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use uuid::Uuid;

const ENABLED: &str = "SCRCompileRTFUseColumnsKey";
const START: &str = "SCRCompileRTFColumnsStartLocationKey";
const COUNT: &str = "SCRCompileRTFNumberOfColumnsKey";
const GAP: &str = "SCRCompileRTFSpaceBetweenColumnsInTwipsKey";

struct Files(PathBuf);

impl Files {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("scribbler-columns-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn preset(&self, name: &str, choices: &[(&str, Value)]) -> PathBuf {
        let path = self.path(name);
        Value::Dictionary(
            choices
                .iter()
                .map(|(key, value)| (key.to_string(), value.clone()))
                .collect(),
        )
        .to_file_xml(&path)
        .unwrap();
        path
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        if std::env::var_os("SCRIBBLER_RETAIN_COLUMN_TEST_OUTPUTS").is_some() {
            eprintln!("Column test outputs: {}", self.0.display());
        } else {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
}

fn project(markers: &[&str]) -> Project {
    let mut project = Project::new("Column test");
    project.items[0].children = markers
        .iter()
        .enumerate()
        .map(|(index, marker)| {
            let mut item = Item::new(format!("Document {index}"), Kind::Text);
            item.text = marker.to_string();
            item
        })
        .collect();
    project
}

fn sections<'a>(
    project: &'a Project,
    parts: &[(usize, CompileSectionRole)],
) -> Vec<CompileSection<'a>> {
    parts
        .iter()
        .map(|&(index, role)| CompileSection {
            item: &project.items[0].children[index],
            role,
        })
        .collect()
}

fn manuscript(project: &Project) -> Vec<CompileSection<'_>> {
    project.items[0]
        .children
        .iter()
        .map(|item| CompileSection {
            item,
            role: CompileSectionRole::MainText,
        })
        .collect()
}

fn settings(
    format: CompileFormat,
    start: ColumnStart,
    count: u8,
    gap_twips: u16,
) -> CompileSettings {
    CompileSettings {
        format,
        text_columns: TextColumns {
            enabled: true,
            start,
            count,
            gap_twips,
        },
        ..CompileSettings::default()
    }
}

fn export(
    settings: &CompileSettings,
    project: &Project,
    sections: &[CompileSection<'_>],
    path: &Path,
) {
    if settings.format == CompileFormat::Odt {
        assert!(
            settings
                .renderer(project, &project.title)
                .export_odt_with_packager(sections, path, None, |_| true)
                .unwrap()
        );
    } else {
        settings
            .export_word_processing_with_author_defaults(
                project,
                sections.iter().copied(),
                &project.title,
                None,
                path,
            )
            .unwrap();
    }
}

fn ordered(text: &str, markers: &[&str]) {
    let mut rest = text;
    for marker in markers {
        rest = rest
            .split_once(marker)
            .unwrap_or_else(|| panic!("Missing {marker:?} in {rest:?}"))
            .1;
    }
}

fn xml_member(path: &Path, member: &str) -> String {
    let output = Command::new("unzip")
        .arg("-p")
        .arg(path)
        .arg(member)
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap()
}

fn reopen(format: CustomFormat, project: &mut Project, path: &Path) -> CompileSettings {
    let mut settings = CompileSettings {
        format: CompileFormat::Rtf,
        ..Default::default()
    };
    let key = settings
        .store_custom_format(None, CustomFormatScope::Project, format)
        .unwrap();
    assert!(settings.select_custom_format(key));
    project.compile_settings = Some(settings);
    project.write(path).unwrap();
    let mut settings = Project::read(path).unwrap().compile_settings.unwrap();
    settings.normalize_custom_selection();
    assert_eq!(settings.custom_format(), Some(key));
    settings
}

#[test]
fn cwc_t01_defaults_and_disabled_import_round_trip() {
    let files = Files::new();
    let omitted = files.preset("omitted.plist", &[]);
    let disabled = files.preset(
        "disabled.plist",
        &[
            (ENABLED, false.into()),
            (START, 2.into()),
            (COUNT, 4.into()),
            (GAP, 1080.into()),
        ],
    );
    for (name, preset, expected) in [
        ("omitted", omitted, TextColumns::default()),
        (
            "disabled",
            disabled,
            TextColumns {
                enabled: false,
                start: ColumnStart::AfterFrontMatter,
                count: 4,
                gap_twips: 1080,
            },
        ),
    ] {
        let draft = LegacyCompileArchive::read(&preset)
            .unwrap()
            .draft()
            .unwrap();
        assert_eq!(draft.design.text_columns, expected);
        let mut project = project(&["FrontMarker", "BodyMarker"]);
        let mut settings = reopen(
            draft,
            &mut project,
            &files.path(&format!("{name}.scribbler")),
        );
        assert_eq!(settings.text_columns, expected);
        let selected = sections(
            &project,
            &[
                (0, CompileSectionRole::FrontMatter),
                (1, CompileSectionRole::MainText),
            ],
        );
        let output = files.path(&format!("{name}.rtf"));
        export(&settings, &project, &selected, &output);
        assert!(!fs::read_to_string(&output).unwrap().contains("\\cols"));
        if name == "disabled" {
            let key = settings.custom_format().unwrap();
            let mut draft = settings
                .custom_formats(CustomFormatScope::Project)
                .next()
                .unwrap()
                .clone();
            draft.design.text_columns.enabled = true;
            let key = settings
                .store_custom_format(Some(key), key.scope, draft)
                .unwrap();
            assert!(settings.select_custom_format(key));
            let output = files.path("reenabled.rtf");
            export(&settings, &project, &selected, &output);
            ordered(
                &fs::read_to_string(output).unwrap(),
                &["FrontMarker", r"\cols4\colsx1080", "BodyMarker"],
            );
        }
    }
}

#[test]
fn cwc_t02_first_page_rtf_content_and_gap() {
    let files = Files::new();
    let markers = ["AlphaMarker", "BetaMarker", "GammaMarker"];
    let project = project(&markers);
    let mut settings = settings(CompileFormat::Rtf, ColumnStart::FirstPage, 2, 180);
    let mut plain_exports = Vec::new();
    for enabled in [true, false] {
        settings.text_columns.enabled = enabled;
        let output = files.path(if enabled {
            "enabled.rtf"
        } else {
            "disabled.rtf"
        });
        export(&settings, &project, &manuscript(&project), &output);
        let rtf = fs::read_to_string(&output).unwrap();
        ordered(&rtf, &markers);
        if enabled {
            ordered(&rtf, &[r"\cols2\colsx180", markers[0]]);
        } else {
            assert!(!rtf.contains(r"\cols"));
        }
        #[cfg(target_os = "macos")]
        {
            let readback = Command::new("/usr/bin/textutil")
                .args(["-convert", "txt", "-stdout"])
                .arg(output)
                .output()
                .unwrap();
            assert!(readback.status.success());
            let plain = String::from_utf8(readback.stdout).unwrap();
            ordered(&plain, &markers);
            plain_exports.push(plain);
        }
    }
    #[cfg(target_os = "macos")]
    assert_eq!(plain_exports[0], plain_exports[1]);
}

#[test]
fn cwc_t03_delayed_rtf_empty_sections_and_page_break() {
    let files = Files::new();
    let project = project(&["OneMarker", "TwoMarker", "ThreeMarker", ""]);
    let mut settings = settings(CompileFormat::Rtf, ColumnStart::AfterFirstDocument, 3, 720);
    let selected = sections(
        &project,
        &[
            (0, CompileSectionRole::MainText),
            (1, CompileSectionRole::MainText),
            (2, CompileSectionRole::MainText),
        ],
    );
    let output = files.path("continuous.rtf");
    export(&settings, &project, &selected, &output);
    let rtf = fs::read_to_string(output).unwrap();
    ordered(
        &rtf,
        &[
            "OneMarker",
            r"\sect\sectd\sbknone\cols3\colsx720",
            "TwoMarker",
            "ThreeMarker",
        ],
    );
    settings.set_item_layout(selected[1].item.id, Some(SectionLayout::TextOnNewPage));
    let with_empty = sections(
        &project,
        &[
            (0, CompileSectionRole::MainText),
            (3, CompileSectionRole::MainText),
            (1, CompileSectionRole::MainText),
            (2, CompileSectionRole::MainText),
        ],
    );
    let output = files.path("page.rtf");
    export(&settings, &project, &with_empty, &output);
    let rtf = fs::read_to_string(output).unwrap();
    ordered(
        &rtf,
        &[
            "OneMarker",
            r"\sect\sectd\sbkpage\cols3\colsx720",
            "TwoMarker",
            "ThreeMarker",
        ],
    );
    assert_eq!(rtf.matches(r"\sbkpage").count(), 1);
    assert!(!rtf.contains(r"\page"));
    let output = files.path("one.rtf");
    export(&settings, &project, &selected[..1], &output);
    let rtf = fs::read_to_string(output).unwrap();
    assert!(!rtf.contains(r"\sect") && !rtf.contains(r"\cols"));
}

#[test]
fn cwc_t04_odt_front_matter_boundary() {
    use CompileSectionRole::{BackMatter, FrontMatter, MainText};
    let files = Files::new();
    let project = project(&["FrontOne", "FrontTwo", "BodyOne", "BodyTwo", "BackOne"]);
    let settings = settings(CompileFormat::Odt, ColumnStart::AfterFrontMatter, 4, 1080);
    for (name, selection, before, inside) in [
        (
            "full.odt",
            vec![
                (0, FrontMatter),
                (1, FrontMatter),
                (2, MainText),
                (3, MainText),
            ],
            vec!["FrontOne", "FrontTwo"],
            vec!["BodyOne", "BodyTwo"],
        ),
        (
            "exclude-last.odt",
            vec![(0, FrontMatter), (2, MainText), (3, MainText)],
            vec!["FrontOne"],
            vec!["BodyOne", "BodyTwo"],
        ),
        (
            "no-front.odt",
            vec![(2, MainText), (3, MainText)],
            vec![],
            vec!["BodyOne", "BodyTwo"],
        ),
        (
            "no-manuscript.odt",
            vec![(0, FrontMatter), (4, BackMatter)],
            vec!["FrontOne", "BackOne"],
            vec![],
        ),
    ] {
        let output = files.path(name);
        export(
            &settings,
            &project,
            &sections(&project, &selection),
            &output,
        );
        let xml = xml_member(&output, "content.xml");
        roxmltree::Document::parse(&xml).unwrap();
        let body = xml.split_once("<office:text>").unwrap().1;
        if inside.is_empty() {
            assert!(!xml.contains("<style:columns"));
            ordered(body, &before);
            continue;
        }
        assert!(xml.contains(r#"<style:columns fo:column-count="4" fo:column-gap="54pt"/>"#));
        let (outside, columns) = body.split_once("<text:section ").unwrap();
        ordered(outside, &before);
        ordered(columns.split_once("</text:section>").unwrap().0, &inside);
        assert_eq!(xml.contains("FrontTwo"), name == "full.odt");
    }
}

#[test]
fn cwc_t05_custom_gap_validation_and_cancel() {
    let files = Files::new();
    let source = files.preset(
        "custom.plist",
        &[
            (ENABLED, true.into()),
            (START, 1.into()),
            (COUNT, 3.into()),
            (GAP, 420.into()),
        ],
    );
    let bytes = fs::read(&source).unwrap();
    let catalog = CompileSettings::default();
    let snapshot = serde_json::to_vec(&catalog).unwrap();
    let draft = CustomFormat::read_legacy_preset(&source).unwrap();
    assert_eq!(
        draft.design.text_columns,
        TextColumns {
            enabled: true,
            start: ColumnStart::AfterFirstDocument,
            count: 3,
            gap_twips: 420
        }
    );
    drop(CustomFormat::read_legacy_preset(&source).unwrap());
    assert_eq!(serde_json::to_vec(&catalog).unwrap(), snapshot);
    let mut project = project(&["BeforeMarker", "AfterMarker"]);
    let mut settings = reopen(draft, &mut project, &files.path("custom.scribbler"));
    assert_eq!(settings.text_columns.gap_twips, 420);
    let output = files.path("custom.rtf");
    export(&settings, &project, &manuscript(&project), &output);
    ordered(
        &fs::read_to_string(output).unwrap(),
        &["BeforeMarker", r"\cols3\colsx420", "AfterMarker"],
    );
    let key = settings.custom_format().unwrap();
    let mut draft = settings
        .custom_formats(CustomFormatScope::Project)
        .next()
        .unwrap()
        .clone();
    draft.design.text_columns.gap_twips = 720;
    settings
        .store_custom_format(Some(key), key.scope, draft)
        .unwrap();
    assert!(settings.select_custom_format(key));
    let output = files.path("menu.rtf");
    export(&settings, &project, &manuscript(&project), &output);
    assert!(
        fs::read_to_string(output)
            .unwrap()
            .contains(r"\cols3\colsx720")
    );
    assert_eq!(fs::read(source).unwrap(), bytes);

    for (name, key, value, feedback) in [
        ("unknown.plist", START, 19.into(), false),
        ("bad-count.plist", COUNT, "three".into(), true),
        ("bad-gap.plist", GAP, (-1_i64).into(), true),
    ] {
        let source = files.preset(name, &[(key, value)]);
        let bytes = fs::read(&source).unwrap();
        let draft = CustomFormat::read_legacy_preset(&source).unwrap();
        assert_eq!(draft.design.text_columns, TextColumns::default());
        assert_eq!(
            draft
                .legacy_options
                .as_ref()
                .unwrap()
                .unsupported
                .contains(&key.to_owned()),
            feedback
        );
        let reopened = reopen(
            draft,
            &mut project,
            &files.path(&format!("{name}.scribbler")),
        );
        assert_eq!(reopened.text_columns, TextColumns::default());
        assert_eq!(fs::read(source).unwrap(), bytes);
    }
}

#[test]
fn cwc_t06_docx_delayed_breaks_rtfd_unchanged_and_retry() {
    let files = Files::new();
    let project = project(&["BeforeMarker", "AfterMarker"]);
    let selected = manuscript(&project);
    let mut settings = settings(CompileFormat::Docx, ColumnStart::AfterFirstDocument, 3, 420);
    let format = CustomFormat::new("Columns".into(), CompilePreset::Default, &settings);
    let key = settings
        .store_custom_format(None, CustomFormatScope::Project, format)
        .unwrap();
    assert!(settings.select_custom_format(key));
    let error = settings
        .export_word_processing_with_author_defaults(
            &project,
            selected.iter().copied(),
            &project.title,
            None,
            &files.path("missing/document.docx"),
        )
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    assert_eq!(settings.custom_format(), Some(key));
    for (output, transition) in [("continuous.docx", "continuous"), ("page.docx", "nextPage")] {
        if transition == "nextPage" {
            settings.set_item_layout(selected[1].item.id, Some(SectionLayout::TextOnNewPage));
        }
        let output = files.path(output);
        export(&settings, &project, &selected, &output);
        let xml = xml_member(&output, "word/document.xml");
        assert_docx_geometry(
            &xml,
            if transition == "continuous" {
                "12239"
            } else {
                "12240"
            },
            "15840",
            if transition == "continuous" {
                "1439"
            } else {
                "1440"
            },
            2,
        );
        assert_eq!(
            xml.matches("<w:footerReference").count(),
            if transition == "continuous" { 2 } else { 0 }
        );
        assert_eq!(
            xml.matches("<w:pgNumType").count(),
            if transition == "continuous" { 1 } else { 0 }
        );
        // The first section's properties belong to its last paragraph.
        assert_eq!(xml.matches("<w:sectPr>").count(), 2);
        assert!(xml.contains(r#"<w:cols w:num="1"/>"#));
        ordered(
            &xml,
            &[
                "BeforeMarker",
                "AfterMarker",
                &format!(r#"<w:type w:val="{transition}"/>"#),
                r#"<w:cols w:num="3" w:space="420"/>"#,
            ],
        );
        assert!(!xml.contains(r#"<w:br w:type="page"/>"#));
    }
    let flow_project = self::project(&[
        &"BeforeMarker This paragraph shows the width of the single-column opening page. Two sentences make paragraph wraps visible.\n".repeat(8),
        &"AfterMarker This paragraph flows through the column layout. Two sentences make the narrower line width visible.\n".repeat(24),
    ]);
    settings.set_item_layout(
        flow_project.items[0].children[1].id,
        Some(SectionLayout::TextOnNewPage),
    );
    export(
        &settings,
        &flow_project,
        &manuscript(&flow_project),
        &files.path("page-flow.docx"),
    );

    settings.format = CompileFormat::Rtfd;
    let enabled = files.path("enabled.rtfd");
    export(&settings, &project, &selected, &enabled);
    settings.text_columns.enabled = false;
    let disabled = files.path("disabled.rtfd");
    export(&settings, &project, &selected, &disabled);
    let enabled = fs::read_to_string(enabled.join("TXT.rtf")).unwrap();
    let disabled = fs::read_to_string(disabled.join("TXT.rtf")).unwrap();
    assert_eq!(enabled, disabled);
    ordered(&enabled, &["BeforeMarker", "AfterMarker"]);
}

#[test]
fn cwc_t06_docx_geometry_for_initial_continuous_and_disabled_columns() {
    let files = Files::new();
    let project = project(&["BeforeMarker", "AfterMarker"]);
    let selected = manuscript(&project);
    let mut settings = settings(CompileFormat::Docx, ColumnStart::FirstPage, 3, 420);
    // An assigned layout routes through the writer without the default footer
    // or explicit design geometry, even when there is no page break.
    settings.set_item_layout(selected[0].item.id, Some(SectionLayout::Text));
    for (name, expected_sections) in [
        ("initial.docx", 1),
        ("continuous-fallback.docx", 2),
        ("disabled.docx", 0),
    ] {
        let output = files.path(name);
        export(&settings, &project, &selected, &output);
        let xml = xml_member(&output, "word/document.xml");
        assert_docx_geometry(&xml, "12240", "15840", "1440", expected_sections);
        assert!(!xml.contains("<w:footerReference") && !xml.contains("<w:pgNumType"));
        assert_eq!(
            xml.contains(r#"<w:cols w:num="3" w:space="420"/>"#),
            expected_sections > 0
        );
        settings.text_columns.start = ColumnStart::AfterFirstDocument;
        settings.text_columns.enabled = name == "initial.docx";
    }
}

#[test]
fn cwc_t06_docx_keeps_designed_page_geometry() {
    use crate::compile::word_processing::Section;
    use crate::print::{PageLayout, Paper};
    let files = Files::new();
    let output = files.path("designed.docx");
    let layout = PageLayout {
        paper: Paper::Legal,
        landscape: true,
        margin_points: 54,
        ..PageLayout::default()
    };
    crate::compile::docx::write(
        &[
            Section::plain("BeforeMarker"),
            Section {
                page_break_before: true,
                column_layout: Some(ColumnLayout {
                    count: 3,
                    gap_twips: 420,
                    initial: false,
                }),
                ..Section::plain("AfterMarker")
            },
        ],
        false,
        Some(&layout),
        &output,
    )
    .unwrap();
    let xml = xml_member(&output, "word/document.xml");
    assert_docx_geometry(&xml, "20160", "12240", "1080", 2);
    assert_eq!(xml.matches(r#"w:orient="landscape""#).count(), 2);
    assert!(!xml.contains("<w:footerReference") && !xml.contains("<w:pgNumType"));
}

fn assert_docx_geometry(xml: &str, width: &str, height: &str, margin: &str, count: usize) {
    const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let document = roxmltree::Document::parse(xml).unwrap();
    let properties = document
        .descendants()
        .filter(|node| node.has_tag_name((WORD, "sectPr")))
        .collect::<Vec<_>>();
    assert_eq!(properties.len(), count);
    for section in properties {
        let size = section
            .children()
            .find(|node| node.has_tag_name((WORD, "pgSz")))
            .unwrap();
        assert_eq!(size.attribute((WORD, "w")), Some(width));
        assert_eq!(size.attribute((WORD, "h")), Some(height));
        let margins = section
            .children()
            .find(|node| node.has_tag_name((WORD, "pgMar")))
            .unwrap();
        for side in ["top", "right", "bottom", "left"] {
            assert_eq!(margins.attribute((WORD, side)), Some(margin));
        }
    }
}
