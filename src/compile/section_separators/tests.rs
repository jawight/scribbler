use super::*;
use crate::{
    compile::{
        CompilePreset, CompileSection, CompileSectionRole, CompileSettings, CustomFormat,
        CustomFormatScope,
    },
    project::Project,
};
use SectionSeparator::{Custom, Double, PageBreak, Single};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

struct Outputs(PathBuf);

impl Outputs {
    fn new() -> Self {
        let directory =
            std::env::temp_dir().join(format!("scribbler-separators-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        Self(directory)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Outputs {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn project(sections: &[(Kind, &str, &str)]) -> Project {
    let mut project = Project::new("Separators");
    project.items[0].children = sections
        .iter()
        .map(|&(kind, title, text)| {
            let mut item = Item::new(title, kind);
            item.text = text.into();
            item
        })
        .collect();
    project
}

fn sections(project: &Project) -> Vec<CompileSection<'_>> {
    project.items[0]
        .children
        .iter()
        .map(|item| CompileSection {
            item,
            role: CompileSectionRole::MainText,
        })
        .collect()
}

fn plain(project: &Project, settings: &CompileSettings, path: &Path) -> String {
    settings
        .renderer(project, &project.title)
        .export_plain_text(&sections(project), path)
        .unwrap();
    fs::read_to_string(path).unwrap()
}

fn plain_settings(separators: SectionSeparators) -> CompileSettings {
    CompileSettings {
        format: CompileFormat::PlainText,
        section_separators: Some(separators),
        ..CompileSettings::default()
    }
}

fn rules() -> SectionSeparators {
    SectionSeparators {
        folder: SectionSeparatorSet {
            before: PageBreak,
            between: Single,
            ..SectionSeparatorSet::default()
        },
        text: SectionSeparatorSet {
            before: Custom("✦".into()),
            between: Double,
            ..SectionSeparatorSet::default()
        },
        ..SectionSeparators::default()
    }
}

#[test]
fn css_t01_broad_transitions_use_incoming_boundary() {
    let project = project(&[
        (Kind::Folder, "FIRST", ""),
        (Kind::Folder, "SECOND", ""),
        (Kind::Text, "", "THIRD"),
        (Kind::Text, "", "FOURTH"),
        (Kind::Folder, "FIFTH", ""),
    ]);
    let mut settings = plain_settings(rules());
    let outputs = Outputs::new();
    let output = outputs.path("compile.txt");
    let expected = "FIRST\nSECOND\n✦\nTHIRD\n\nFOURTH\u{c}FIFTH";
    assert_eq!(plain(&project, &settings, &output), expected);

    // The explicit After on the final item must not add a suffix.
    settings
        .section_separators
        .as_mut()
        .unwrap()
        .layouts
        .insert(
            SectionLayout::Title,
            SectionSeparatorSet {
                before: PageBreak,
                after: Custom("TRAILING".into()),
                after_enabled: true,
                ..SectionSeparatorSet::default()
            },
        );
    settings.set_item_layout(project.items[0].children[4].id, Some(SectionLayout::Title));
    assert_eq!(plain(&project, &settings, &output), expected);
}

#[test]
fn css_t02_layout_overrides_and_inheritance_survive_reopen() {
    use SectionLayout::{Text, TextAndNotes, Title};
    let mut project = project(&[
        (Kind::Text, "", "A"),
        (Kind::Text, "", "B"),
        (Kind::Text, "C", ""),
        (Kind::Text, "", "D"),
        (Kind::Text, "", "E"),
        (Kind::Text, "", "F"),
    ]);
    let outputs = Outputs::new();
    let output = outputs.path("compile.txt");
    let mut design = rules();
    design.layouts.insert(
        Text,
        SectionSeparatorSet {
            before: Custom("text before".into()),
            between: Custom("same layout".into()),
            after: Custom("after".into()),
            after_enabled: false,
        },
    );
    design.layouts.insert(
        Title,
        SectionSeparatorSet {
            before: Custom("title before".into()),
            ..SectionSeparatorSet::default()
        },
    );
    let mut settings = plain_settings(design);
    let key = settings
        .store_custom_format(
            None,
            CustomFormatScope::Project,
            CustomFormat::new("Separators".into(), CompilePreset::Default, &settings),
        )
        .unwrap();
    assert!(settings.select_custom_format(key));
    let ids = project.items[0]
        .children
        .iter()
        .map(|item| item.id)
        .collect::<Vec<_>>();
    for (&id, layout) in ids.iter().zip([
        Some(Text),
        Some(Text),
        Some(Title),
        None,
        Some(TextAndNotes),
        Some(TextAndNotes),
    ]) {
        settings.set_item_layout(id, layout);
    }

    assert_eq!(
        plain(&project, &settings, &output),
        "A\nsame layout\nB\ntitle before\nC\n✦\nD\n✦\nE\n\nF"
    );
    let mut updated = settings
        .custom_formats(CustomFormatScope::Project)
        .next()
        .unwrap()
        .clone();
    updated
        .design
        .section_separators
        .as_mut()
        .unwrap()
        .layouts
        .get_mut(&Text)
        .unwrap()
        .after_enabled = true;
    settings
        .store_custom_format(Some(key), CustomFormatScope::Project, updated)
        .unwrap();
    assert!(settings.select_custom_format(key));
    let expected = "A\nafter\nB\nafter\nC\n✦\nD\n✦\nE\n\nF";
    assert_eq!(plain(&project, &settings, &output), expected);

    project.compile_settings = Some(settings);
    let native = outputs.path("project.scribbler");
    project.write(&native).unwrap();
    project = Project::read(&native).unwrap();
    let mut reopened = project.compile_settings.clone().unwrap();
    reopened.normalize_custom_selection();
    assert_eq!(reopened.custom_format(), Some(key));
    assert_eq!(plain(&project, &reopened, &output), expected);
}

#[test]
fn css_t04_plain_bytes_paged_offsets_and_epub_entries() {
    let mut project = project(&[
        (Kind::Folder, "A", ""),
        (Kind::Folder, "B", ""),
        (Kind::Text, "Chapter C", "C"),
        (Kind::Text, "Chapter D", "D"),
        (Kind::Folder, "E", ""),
    ]);
    let outputs = Outputs::new();
    let mut settings = plain_settings(rules());
    let output = outputs.path("compile.txt");
    assert_eq!(plain(&project, &settings, &output), "A\nB\n✦\nC\n\nD\u{c}E");

    project.items[0].children[2].text = "C\n\nAuthored\n\n\n".into();
    assert_eq!(
        plain(&project, &settings, &output),
        "A\nB\n✦\nC\n\nAuthored\n\n\nD\u{c}E"
    );

    let item = &mut project.items[0].children[3];
    let mut rich = crate::rich_text::RichText::default();
    assert!(
        rich.add_annotation(
            &item.text,
            0..1,
            crate::rich_text::AnnotationKind::Footnote,
            "Note"
        )
        .is_some()
    );
    item.rich_text = Some(rich);
    for route in [CompileFormat::Print, CompileFormat::Pdf] {
        settings.format = route;
        let mut renderer = settings.renderer(&project, &project.title);
        assert!(renderer.render_sections(&[]).is_empty());
        let parts = renderer.render_sections(&sections(&project));
        let text = parts.join("\n");
        assert_eq!(text, "A\nB\n✦\nC\n\nAuthored\n\n\nD1\u{c}E");
        let empty = Item::new("Omitted body", Kind::Text);
        let empty_section = CompileSection {
            item: &empty,
            role: CompileSectionRole::MainText,
        };
        let mut empty_renderer = settings.renderer(&project, &project.title);
        assert!(
            empty_renderer
                .render_sections(&[empty_section])
                .join("\n")
                .is_empty()
        );
        let note = &renderer.page_footnotes()[0];
        assert_eq!(&text[note.offset..note.offset + 1], "1");
        let centered = &renderer.page_paragraphs()[0];
        assert_eq!(centered.format.alignment, ParagraphAlignment::Center);
        assert!(text[centered.start..].starts_with("✦\n"));

        #[cfg(target_os = "macos")]
        {
            let layout = settings.effective_page_layout();
            let footnotes = renderer.page_footnotes();
            let formats = renderer.page_formats();
            assert_eq!(
                crate::print::count_compiled_pages(&text, footnotes, formats, &layout).unwrap(),
                2
            );
            if route == CompileFormat::Pdf {
                let pdf = outputs.path("compile.pdf");
                crate::print::write_compiled_pdf_with_body(
                    &[&text],
                    crate::print::PdfBody {
                        footnotes,
                        formats,
                        paragraphs: renderer.page_paragraphs(),
                        ..crate::print::PdfBody::default()
                    },
                    &layout,
                    &|_| None,
                    &pdf,
                )
                .unwrap();
                let pages = pdf_text(&pdf);
                assert_eq!(pages.len(), 2, "{pages:?}");
                assert!(pages[0].contains("Authored") && pages[0].contains("✦"));
                assert_eq!(pages[1].trim(), "E");
            }
        }
    }

    settings.format = CompileFormat::Ebook;
    let with_rules = outputs.path("configured.epub");
    let without_rules = outputs.path("default.epub");
    for path in [&with_rules, &without_rules] {
        settings
            .export_ebook(
                &project,
                sections(&project).into_iter(),
                &project.title,
                path,
            )
            .unwrap();
        settings.section_separators = None;
    }
    for entry in ["EPUB/chapter-1.xhtml", "EPUB/contents.xhtml"] {
        let read = |path: &Path| {
            let result = std::process::Command::new("/usr/bin/unzip")
                .arg("-p")
                .arg(path)
                .arg(entry)
                .output()
                .unwrap();
            assert!(result.status.success(), "{entry}");
            result.stdout
        };
        assert_eq!(read(&with_rules), read(&without_rules), "{entry}");
    }
}

#[cfg(target_os = "macos")]
fn pdf_text(path: &Path) -> Vec<String> {
    use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
    use objc2_foundation::NSString;

    let bytes = fs::read(path).unwrap();
    // NSData copies the bytes. Retained pages stay alive while their strings are read.
    unsafe {
        let data: Retained<AnyObject> = msg_send![class!(NSData), dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(), length: bytes.len()];
        let document: Retained<AnyObject> =
            msg_send![msg_send![class!(PDFDocument), alloc], initWithData: &*data];
        let count: usize = msg_send![&*document, pageCount];
        (0..count)
            .map(|index| {
                let page: Retained<AnyObject> = msg_send![&*document, pageAtIndex: index];
                let text: Retained<NSString> = msg_send![&*page, string];
                text.to_string()
            })
            .collect()
    }
}

#[test]
fn css_t05_legacy_choices_and_fallbacks_reach_saved_output() {
    let outputs = Outputs::new();
    let import = |entries: &[(&str, plist::Value)]| {
        let path = outputs.path("legacy.plist");
        plist::Value::Dictionary(
            entries
                .iter()
                .map(|(key, value)| (key.to_string(), value.clone()))
                .collect(),
        )
        .to_file_xml(&path)
        .unwrap();
        CustomFormat::read_legacy_preset(&path).unwrap()
    };
    let varied = import(&[
        ("SCRCompileTextAndFolderSectionSeparatorKey", 0u64.into()),
        (
            "SCRCompileTextAndFolderCustomSeparatorStringKey",
            "◇".into(),
        ),
        ("SCRCompileFolderSectionSeparatorKey", 1u64.into()),
        ("SCRCompileFolderAndTextSectionSeparatorKey", 3u64.into()),
        ("SCRCompileTextSectionSeparatorKey", 2u64.into()),
    ]);
    assert!(
        varied
            .legacy_options
            .as_ref()
            .unwrap()
            .unsupported
            .is_empty()
    );
    let design = varied.design.section_separators.as_ref().unwrap();
    assert_eq!(design.folder.before, Custom("◇".into()));
    assert_eq!(design.folder.between, Single);
    assert_eq!(design.folder.after, PageBreak);
    assert!(!design.folder.after_enabled);
    assert_eq!(design.text.before, PageBreak);
    assert_eq!(design.text.between, Double);
    assert_eq!(design.text.after, Custom("◇".into()));
    assert!(!design.text.after_enabled);
    assert!(design.layouts.is_empty());
    assert!(varied.design.section_type_layouts.is_empty());

    let missing = import(&[]).design.section_separators.unwrap();
    assert_eq!(
        [
            missing.folder.before,
            missing.folder.between,
            missing.folder.after
        ],
        [PageBreak, PageBreak, Double]
    );
    assert_eq!(
        [
            missing.text.before,
            missing.text.between,
            missing.text.after
        ],
        [Double, Double, PageBreak]
    );
    assert!(!missing.folder.after_enabled && !missing.text.after_enabled);
    let missing_custom = import(&[("SCRCompileFolderSectionSeparatorKey", 0u64.into())]);
    assert_eq!(
        missing_custom
            .design
            .section_separators
            .unwrap()
            .folder
            .between,
        Custom(String::new())
    );

    let format_path = outputs.path("legacy.scribbler-format");
    varied.write(&format_path).unwrap();
    let restored = CustomFormat::read(&format_path).unwrap();
    assert_eq!(varied, restored);
    let project = project(&[
        (Kind::Folder, "A", ""),
        (Kind::Folder, "B", ""),
        (Kind::Text, "", "C"),
        (Kind::Text, "", "D"),
        (Kind::Folder, "E", ""),
    ]);
    let mut settings = CompileSettings {
        format: CompileFormat::PlainText,
        ..CompileSettings::default()
    };
    let key = settings
        .store_custom_format(None, CustomFormatScope::Project, restored)
        .unwrap();
    assert!(settings.select_custom_format(key));
    assert_eq!(
        plain(&project, &settings, &outputs.path("compile.txt")),
        "A\nB\u{c}C\n\nD\n◇\nE"
    );
}

#[test]
fn css_t06_unconfigured_and_dedicated_exporters_keep_serialization() {
    let project = project(&[
        (Kind::Text, "First", "INT. FIRST - DAY"),
        (Kind::Text, "Second", "INT. SECOND - NIGHT"),
    ]);
    let outputs = Outputs::new();
    let path = outputs.path("compile.txt");
    let mut settings: CompileSettings = serde_json::from_str(r#"{"format":"plain_text"}"#).unwrap();
    let older = CustomFormat::new("Older".into(), CompilePreset::Default, &settings);
    let key = settings
        .store_custom_format(None, CustomFormatScope::Project, older)
        .unwrap();
    assert!(settings.select_custom_format(key));
    let baseline = plain(&project, &settings, &path);
    assert_eq!(baseline, "INT. FIRST - DAY\n\nINT. SECOND - NIGHT");
    let different = CustomFormat::new(
        "Different".into(),
        CompilePreset::Default,
        &plain_settings(rules()),
    );
    let different_key = settings
        .store_custom_format(None, CustomFormatScope::Project, different)
        .unwrap();
    assert!(settings.select_custom_format(different_key));
    assert!(settings.select_custom_format(key));
    assert_eq!(plain(&project, &settings, &path), baseline);

    settings.format = CompileFormat::Fountain;
    let script = |settings: &CompileSettings| {
        settings
            .renderer(&project, &project.title)
            .export_fountain(&sections(&project), &path)
            .unwrap();
        fs::read(&path).unwrap()
    };
    let baseline = script(&settings);
    settings.section_separators = Some(rules());
    assert_eq!(script(&settings), baseline);

    settings.format = CompileFormat::Markdown;
    let markup = |settings: &CompileSettings| {
        settings
            .renderer(&project, &project.title)
            .render_sections(&sections(&project))
            .join("\n\n")
    };
    let baseline = markup(&settings);
    settings.section_separators = None;
    assert_eq!(markup(&settings), baseline);
}
