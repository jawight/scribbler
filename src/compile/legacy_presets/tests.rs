use super::*;
use crate::{
    compile::{
        CompileFormat, CompileInclusion, CompileSection, CompileSectionRole, CustomFormatScope,
        SectionLayout,
    },
    interchange::open_scrivener_with_warnings,
    project::Project,
};
use std::{fs, path::PathBuf};
use uuid::Uuid;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("scribbler-lcpi-{}", Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_preset(path: &Path, entries: &[(&str, Value)], binary: bool) {
    let value = Value::Dictionary(
        entries
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect(),
    );
    if binary {
        value.to_file_binary(path).unwrap();
    } else {
        value.to_file_xml(path).unwrap();
    }
}

fn section(item: &crate::project::Item) -> CompileSection<'_> {
    CompileSection {
        item,
        role: CompileSectionRole::MainText,
    }
}

fn inventory(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    fn collect(root: &Path, path: &Path, files: &mut Vec<(PathBuf, Vec<u8>)>) {
        for entry in fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(root).unwrap().to_owned();
            if path.is_dir() {
                files.push((relative, Vec::new()));
                collect(root, &path, files);
            } else {
                files.push((relative, fs::read(path).unwrap()));
            }
        }
    }
    let mut files = Vec::new();
    collect(root, root, &mut files);
    files.sort();
    files
}

#[test]
fn lcpi_t01_packages_and_manifests_preserve_archived_bytes_on_reopen() {
    let fixture = Fixture::new();
    for (version, data, archive) in [
        ("1.5", "Files/Docs", "Settings/compile.plist"),
        (
            "2.0",
            "Files/Data",
            "Settings/LegacyCompile/2/compile.plist",
        ),
    ] {
        let root = fixture.path(&format!("Project-{version}.scriv"));
        let manifest = root.join(format!("Project-{version}.scrivx"));
        let archive = root.join(archive);
        fs::create_dir_all(root.join(data)).unwrap();
        fs::create_dir_all(archive.parent().unwrap()).unwrap();
        write_preset(
            &archive,
            &[
                (NOTES_FIRST, Value::Boolean(false)),
                ("SCRCompileRTFNumberOfColumnsKey", Value::Integer(2.into())),
            ],
            version == "1.5",
        );
        let roots = [
            ("DraftFolder", "Draft"),
            ("ResearchFolder", "Research"),
            ("TrashFolder", "Trash"),
        ];
        let binder = roots.iter().enumerate().map(|(index, (kind, title))| {
            format!(r#"<BinderItem ID="{}" UUID="{}" Type="{kind}"><Title>{title}</Title></BinderItem>"#, index + 1, Uuid::new_v4())
        }).collect::<String>();
        fs::write(
            &manifest,
            format!(
                r#"<ScrivenerProject Version="{version}"><Binder>{binder}</Binder>
</ScrivenerProject>"#
            ),
        )
        .unwrap();
        let version_attribute = if version == "1.5" {
            r#" Version="1.0""#
        } else {
            ""
        };
        fs::write(root.join("Settings/compile.xml"), format!(r#"<CompileSettings{version_attribute}><CurrentFileType>txt</CurrentFileType>
<ProjectSettings><Options><Links><InsertBackLinks>Yes</InsertBackLinks><PlainTextBackLinks>No</PlainTextBackLinks></Links></Options></ProjectSettings>
</CompileSettings>"#)).unwrap();
        let before = inventory(&root);
        for (index, input) in [&root, &manifest].into_iter().enumerate() {
            let opened = open_scrivener_with_warnings(input).unwrap();
            let destination = fixture.path(&format!("Native-{version}-{index}.scribbler"));
            opened.project.write(&destination).unwrap();
            let reopened = Project::read(&destination).unwrap();
            let settings = reopened.compile_settings.as_ref().unwrap();
            assert_eq!(settings.format, CompileFormat::PlainText);
            assert!(settings.plain_text_section_references);
            assert!(!settings.plain_text_identifiers_only);
            assert!(!settings.notes_after_text);
            assert_eq!(
                settings.custom_formats(CustomFormatScope::Project).count(),
                0
            );
            let archive = reopened.legacy_compile_archive.as_ref().unwrap();
            assert_eq!(
                Some(archive),
                opened.project.legacy_compile_archive.as_ref()
            );
            let draft = archive.draft().unwrap();
            assert_eq!(draft.name, DEFAULT_NAME);
            let options = draft.legacy_options.unwrap();
            assert_eq!(options.notes_after_text, Some(true));
            assert!(options.unsupported.is_empty());
        }
        assert_eq!(inventory(&root), before);
    }
}

#[test]
fn lcpi_t02_rebuild_only_archive_workflow_and_plain_text_output() {
    let fixture = Fixture::new();
    let path = fixture.path("archive.plist");
    write_preset(
        &path,
        &[(NOTES_FIRST, true.into()), (INCLUDE_SUBTITLES, true.into())],
        false,
    );
    let mut project = Project::new("Story");
    let item = &mut project.items[0].children[0];
    item.text = "Manuscript".into();
    let mut settings = CompileSettings {
        format: CompileFormat::PlainText,
        plain_text_section_references: true,
        plain_text_identifiers_only: true,
        ..CompileSettings::default()
    };
    let mut draft = LegacyCompileArchive::read(&path).unwrap().draft().unwrap();
    assert_eq!(draft.name, DEFAULT_NAME);
    assert!(draft.design.section_type_layouts.is_empty());
    assert!(settings.custom_format().is_none());
    draft.name = "Archived manuscript".into();
    let key = settings
        .store_custom_format(None, CustomFormatScope::Project, draft)
        .unwrap();
    assert!(settings.select_custom_format(key));
    assert_eq!(settings.active_custom_name(), Some("Archived manuscript"));
    assert!(!settings.notes_after_text);
    assert!(!settings.suppress_section_subtitles);
    let output = fixture.path("story.txt");
    let item = &project.items[0].children[0];
    settings
        .renderer(&project, "Story")
        .export_plain_text(&[section(item)], &output)
        .unwrap();
    assert!(
        fs::read_to_string(output)
            .unwrap()
            .starts_with(&format!("<ID:{:X}>\nManuscript", item.id.hyphenated()))
    );
}

#[test]
fn lcpi_t03_other_presets_keep_explicit_options_independent() {
    let fixture = Fixture::new();
    let mut project = Project::new("Story");
    let item = &mut project.items[0].children[0];
    item.text = "Manuscript".into();
    item.notes = Some("Notes marker".into());
    let item_id = item.id;
    let scope = project.items[0].id;
    let mut settings = CompileSettings {
        format: CompileFormat::PlainText,
        notes_after_text: true,
        suppress_section_subtitles: true,
        scope: Some(scope),
        inclusion: CompileInclusion::All,
        ..CompileSettings::default()
    };
    let other = CustomFormat::new(
        "Existing".into(),
        CompilePreset::Default,
        &CompileSettings::default(),
    );
    let other_key = settings
        .store_custom_format(None, CustomFormatScope::Project, other)
        .unwrap();
    for (index, (notes_first, include_subtitles, expected)) in [
        (Some(true), Some(false), "Notes marker\n\nManuscript"),
        (Some(false), Some(true), "Manuscript\n\nNotes\nNotes marker"),
        (None, Some(true), "Manuscript\n\nNotes\nNotes marker"),
        (Some(true), None, "Notes marker\n\nManuscript"),
        (None, None, "Manuscript\n\nNotes marker"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut entries = vec![
            (TITLE, Value::String("Imported title".into())),
            ("SCRCompileConvertSpacingToPlainTextKey", false.into()),
            (
                "SCRCompilePlainTextConversionTypeKey",
                Value::Integer(2.into()),
            ),
            (
                "SCRCompileTextSectionSeparatorKey",
                Value::Integer(1.into()),
            ),
            ("SCRCompileRTFNumberOfColumnsKey", Value::Integer(2.into())),
        ];
        entries.extend(notes_first.map(|flag| (NOTES_FIRST, flag.into())));
        entries.extend(include_subtitles.map(|flag| (INCLUDE_SUBTITLES, flag.into())));
        let path = fixture.path("template_compile.PLIST");
        write_preset(&path, &entries, index % 2 == 0);
        let mut draft = CustomFormat::read_legacy_preset(&path).unwrap();
        assert_eq!(draft.name, "Imported title");
        assert!(draft.design.section_type_layouts.is_empty());
        let options = draft.legacy_options.as_ref().unwrap();
        assert_eq!(options.notes_after_text, notes_first.map(|flag| !flag));
        assert_eq!(
            options.suppress_section_subtitles,
            include_subtitles.map(|flag| !flag)
        );
        assert_eq!(options.unsupported.len(), 2);
        assert_eq!(draft.design.replacements, Vec::new());
        draft.name = format!("Preset {index}");
        let key = settings
            .store_custom_format(None, CustomFormatScope::Project, draft)
            .unwrap();
        assert!(settings.select_custom_format(key));
        settings.set_item_layout(item_id, Some(SectionLayout::TextAndNotes));
        let path = fixture.path("other.txt");
        let item = project.get(item_id).unwrap();
        settings
            .renderer(&project, "Story")
            .export_plain_text(&[section(item)], &path)
            .unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
        assert_eq!(settings.scope, Some(scope));
        assert_eq!(settings.inclusion, CompileInclusion::All);
        project.compile_settings = Some(settings);
        let native = fixture.path("format.scribbler");
        project.write(&native).unwrap();
        settings = Project::read(&native).unwrap().compile_settings.unwrap();
        settings.normalize_custom_selection();
        assert_eq!(settings.custom_format(), Some(key));
        assert!(settings.select_custom_format(other_key));
        assert!(!settings.notes_after_text);
        assert!(!settings.suppress_section_subtitles);
    }
}

#[test]
fn lcpi_t04_invalid_sources_and_dropped_draft_leave_catalog_unchanged() {
    let fixture = Fixture::new();
    let mut settings = CompileSettings::default();
    let existing = CustomFormat::new("Existing".into(), CompilePreset::Default, &settings);
    let key = settings
        .store_custom_format(None, CustomFormatScope::Project, existing)
        .unwrap();
    assert!(settings.select_custom_format(key));
    let initial = settings.clone();
    let unavailable = fixture.path("unavailable.plist");
    fs::create_dir(&unavailable).unwrap();
    let malformed = fixture.path("malformed.plist");
    fs::write(&malformed, b"<plist><dict>").unwrap();
    let misplaced = fixture.path("misplaced.plist");
    write_preset(&misplaced, &[("arbitrary", true.into())], false);
    let wrong_flag = fixture.path("wrong-flag.plist");
    write_preset(
        &wrong_flag,
        &[(NOTES_FIRST, Value::String("No".into()))],
        false,
    );
    let large = fixture.path("large.plist");
    fs::File::create(&large)
        .unwrap()
        .set_len(MAX_PRESET_BYTES + 1)
        .unwrap();
    let valid = fixture.path("cOmPiLe.plist");
    write_preset(&valid, &[(NOTES_FIRST, true.into())], false);
    let before = inventory(&fixture.0);
    for path in [
        &unavailable,
        &malformed,
        &misplaced,
        &wrong_flag,
        &large,
        &fixture.path("absent.plist"),
    ] {
        assert!(
            CustomFormat::read_legacy_preset(path).is_err(),
            "{}",
            path.display()
        );
        assert_eq!(settings, initial);
    }
    let canceled = CustomFormat::read_legacy_preset(&valid).unwrap();
    assert_eq!(canceled.name, DEFAULT_NAME);
    drop(canceled);
    assert_eq!(settings, initial);
    let mut draft = CustomFormat::read_legacy_preset(&valid).unwrap();
    draft.name = "Saved copy".into();
    let saved = settings
        .store_custom_format(None, CustomFormatScope::Project, draft)
        .unwrap();
    assert_ne!(saved, key);
    assert_eq!(
        settings.custom_formats(CustomFormatScope::Project).count(),
        2
    );
    assert_eq!(inventory(&fixture.0), before);
}

#[test]
fn lcpi_t05_current_format_round_trips_through_catalog() {
    let fixture = Fixture::new();
    let mut design = CompileSettings::default();
    design.switch_output(CompileFormat::Epub2);
    design.notes_after_text = true;
    let section = Uuid::new_v4();
    design.set_section_type_layout(section, Some(SectionLayout::TitleAndText));
    let portable = CustomFormat::new("Portable".into(), CompilePreset::Default, &design);
    let format_file = fixture.path("portable.scribbler-format");
    portable.write(&format_file).unwrap();
    let imported = CustomFormat::read(&format_file).unwrap();
    assert_eq!(imported, portable);
    let mut project = Project::new("Story");
    let mut settings = CompileSettings::default();
    let key = settings
        .store_custom_format(None, CustomFormatScope::Project, imported)
        .unwrap();
    settings.switch_output(CompileFormat::Epub2);
    assert!(settings.select_custom_format(key));
    project.compile_settings = Some(settings);
    let native = fixture.path("native.scribbler");
    project.write(&native).unwrap();
    let mut reopened = Project::read(native).unwrap().compile_settings.unwrap();
    reopened.normalize_custom_selection();
    assert_eq!(reopened.active_custom_name(), Some("Portable"));
    assert!(reopened.notes_after_text);
    assert_eq!(
        reopened.section_type_layout(section),
        Some(SectionLayout::TitleAndText)
    );
}

fn formatting_row(entries: &[(&str, Value)]) -> Value {
    Value::Dictionary(
        entries
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect(),
    )
}

#[test]
fn lcsl_t01_order_distinct_layouts_and_reopen_edits() {
    let fixture = Fixture::new();
    let path = fixture.path("Ordered layouts.plist");
    let row = |number: usize| {
        formatting_row(&[
            ("SCRIncludeTitlesKey", number.is_multiple_of(2).into()),
            ("SCRIncludeTextKey", (!number.is_multiple_of(2)).into()),
            ("SCRTitlePrefixKey", format!("[{number} ").into()),
            ("SCRTitleSuffixKey", format!(" {number}]").into()),
        ])
    };
    write_preset(
        &path,
        &[
            (
                LAYOUT_FAMILIES[2].0,
                Value::Array(vec![row(4), row(5), row(6)]),
            ),
            (LAYOUT_FAMILIES[0].0, Value::Array(vec![row(1), row(2)])),
            (LAYOUT_FAMILIES[1].0, Value::Array(vec![row(3)])),
        ],
        true,
    );
    let mut draft = CustomFormat::read_legacy_preset(&path).unwrap();
    let expected = [
        "Folders (Level 1)",
        "Folders (Level 2+)",
        "Text Groups (Level 1+)",
        "Text (Level 1)",
        "Text (Level 2)",
        "Text (Level 3+)",
    ];
    assert_eq!(draft.section_layouts.len(), expected.len());
    let mut ids = std::collections::BTreeSet::new();
    for (index, (layout, name)) in draft.section_layouts.iter().zip(expected).enumerate() {
        let level = index + 1;
        assert!(ids.insert(layout.id));
        assert_eq!(layout.name, name);
        assert_eq!(layout.include_title, level % 2 == 0);
        assert_eq!(layout.include_text, level % 2 != 0);
        assert_eq!(layout.title_prefix, format!("[{level} "));
        assert_eq!(layout.title_suffix, format!(" {level}]"));
        assert_eq!(layout.separators, None);
    }
    draft.section_layouts[3].include_notes = true;
    draft.section_layouts[3].title_suffix = " (edited)".into();
    let mut project = Project::new("Ordered layouts");
    let settings = project.compile_settings.get_or_insert_default();
    settings
        .store_custom_format(None, CustomFormatScope::Project, draft.clone())
        .unwrap();
    let project_path = fixture.path("Reopened.scribbler");
    project.write(&project_path).unwrap();
    let reopened = Project::read(project_path).unwrap();
    assert_eq!(
        reopened
            .compile_settings
            .unwrap()
            .custom_formats(CustomFormatScope::Project)
            .next(),
        Some(&draft)
    );
}

#[test]
fn lcsl_t02_empty_families_and_independent_defaults() {
    let fixture = Fixture::new();
    let archive_path = fixture.path("compile.plist");
    write_preset(&archive_path, &[(NOTES_FIRST, true.into())], false);
    let draft = LegacyCompileArchive::read(&archive_path)
        .unwrap()
        .draft()
        .unwrap();
    assert!(draft.section_layouts.is_empty());

    let preset = fixture.path("Varied layouts.plist");
    write_preset(
        &preset,
        &[
            (LAYOUT_FAMILIES[1].0, Value::Array(vec![])),
            (
                LAYOUT_FAMILIES[2].0,
                Value::Array(vec![
                    formatting_row(&[]),
                    formatting_row(&[
                        ("SCRIncludeTitlesKey", true.into()),
                        ("SCRIncludeMetaDataKey", true.into()),
                        ("SCRIncludeNotesKey", false.into()),
                        ("SCRIncludeTextKey", true.into()),
                    ]),
                ]),
            ),
        ],
        false,
    );
    let layouts = CustomFormat::read_legacy_preset(&preset)
        .unwrap()
        .section_layouts;
    let [blank, populated] = layouts.as_slice() else {
        panic!("{layouts:?}");
    };
    let mut expected = CustomSectionLayout::new("Text (Level 1)".into());
    assert!(expected.include_text);
    expected.id = blank.id;
    expected.include_text = false;
    assert_eq!(*blank, expected);
    expected.id = populated.id;
    expected.name = "Text (Level 2+)".into();
    expected.include_title = true;
    expected.include_metadata = true;
    expected.include_notes = false;
    expected.include_text = true;
    assert_eq!(*populated, expected);
}

#[test]
fn lcsl_t03_assignments_inheritance_and_explicit_as_is() {
    use crate::{
        metadata::{Choice, FieldDefinition, FieldKind, FieldValue},
        project::Item,
    };

    let fixture = Fixture::new();
    let preset = fixture.path("Assignments.plist");
    write_preset(
        &preset,
        &[
            (
                "SCRCompileTextSectionSeparatorKey",
                Value::Integer(0.into()),
            ),
            ("SCRCompileTextCustomSeparatorStringKey", "BROAD".into()),
            (
                LAYOUT_FAMILIES[2].0,
                Value::Array(vec![formatting_row(&[
                    ("SCRIncludeTitlesKey", true.into()),
                    ("SCRIncludeMetaDataKey", true.into()),
                    ("SCRIncludeTextKey", false.into()),
                    ("SCRTitlePrefixKey", "<$title> [".into()),
                    ("SCRTitleSuffixKey", "]".into()),
                ])]),
            ),
        ],
        false,
    );
    let mut project = Project::new("Assignments");
    let named = Choice::new("Named");
    let as_is = Choice::new("As-Is type");
    let field = FieldDefinition::new("Location", FieldKind::Text);
    project.metadata.sections = vec![named.clone(), as_is.clone()];
    project.metadata.fields.push(field.clone());
    let draft_items = &mut project.items[0].children;
    draft_items.clear();
    for (name, classification) in [("One", named.id), ("Two", named.id), ("Three", as_is.id)] {
        let mut item = Item::new(name, crate::project::Kind::Text);
        item.text = format!("Body {name}");
        item.metadata.section = Some(classification);
        if name == "One" {
            item.metadata
                .set(&field, Some(FieldValue::Text("Library".into())));
        }
        draft_items.push(item);
    }
    let mut settings = CompileSettings {
        format: CompileFormat::PlainText,
        ..CompileSettings::default()
    };
    let mut other_draft = CustomFormat::new("Other".into(), CompilePreset::Default, &settings);
    let other_layout = CustomSectionLayout::new("Other text".into());
    let other_assignment = SectionLayout::Custom(other_layout.id);
    other_draft.section_layouts.push(other_layout);
    let other = settings
        .store_custom_format(None, CustomFormatScope::Project, other_draft)
        .unwrap();
    assert!(settings.select_custom_format(other));
    settings.set_section_type_layout(named.id, Some(other_assignment));
    let draft = CustomFormat::read_legacy_preset(&preset).unwrap();
    let layout = SectionLayout::Custom(draft.section_layouts[0].id);
    let imported = settings
        .store_custom_format(None, CustomFormatScope::Project, draft.clone())
        .unwrap();
    assert_eq!(settings.custom_format(), Some(other));
    assert_eq!(
        settings.section_type_layout(named.id),
        Some(other_assignment)
    );
    assert!(settings.select_custom_format(imported));
    assert_eq!(settings.section_type_layout(named.id), None);
    settings.set_section_type_layout(named.id, Some(layout));
    settings.set_section_type_layout(as_is.id, Some(SectionLayout::AsIs));
    let compile = |project: &Project, settings: &CompileSettings| {
        let destination = fixture.path("output.txt");
        let sections = project.items[0]
            .children
            .iter()
            .map(section)
            .collect::<Vec<_>>();
        settings
            .renderer(project, "Assignments")
            .export_plain_text(&sections, &destination)
            .unwrap();
        fs::read_to_string(destination).unwrap()
    };
    let broad = compile(&project, &settings);
    assert!(
        broad.contains("<$title> [One]\n\nLocation: Library\nBROAD\n<$title> [Two]"),
        "{broad:?}"
    );
    assert!(broad.ends_with("Body Three"), "{broad:?}");
    for hidden in ["Body One", "Body Two", "[Three]"] {
        assert!(!broad.contains(hidden));
    }
    let mut edited = draft;
    edited.section_layouts[0].separators = Some(SectionSeparatorSet {
        between: SectionSeparator::Custom("OVERRIDE".into()),
        ..SectionSeparatorSet::default()
    });
    settings
        .store_custom_format(Some(imported), CustomFormatScope::Project, edited)
        .unwrap();
    settings.normalize_custom_selection();
    assert_eq!(settings.custom_format(), Some(imported));
    let overridden = compile(&project, &settings);
    assert!(
        overridden.contains("Library\nOVERRIDE\n<$title> [Two]"),
        "{overridden:?}"
    );
    let struct_before = project.items.clone();
    project.compile_settings = Some(settings);
    let path = fixture.path("Assignments.scribbler");
    project.write(&path).unwrap();
    let reopened = Project::read(path).unwrap();
    assert_eq!(reopened.items, struct_before);
    let mut settings = reopened.compile_settings.clone().unwrap();
    settings.normalize_custom_selection();
    assert_eq!(settings.section_type_layout(named.id), Some(layout));
    assert_eq!(
        settings.section_type_layout(as_is.id),
        Some(SectionLayout::AsIs)
    );
    assert_eq!(compile(&reopened, &settings), overridden);
    assert!(settings.select_custom_format(other));
    assert_eq!(
        settings.section_type_layout(named.id),
        Some(other_assignment)
    );
}

#[test]
fn lcsl_t04_atomic_validation_cancel_and_retry() {
    let fixture = Fixture::new();
    let invalid_family = fixture.path("Wrong family.plist");
    write_preset(
        &invalid_family,
        &[(LAYOUT_FAMILIES[0].0, true.into())],
        false,
    );
    let invalid_row = fixture.path("Wrong row.plist");
    write_preset(
        &invalid_row,
        &[(
            LAYOUT_FAMILIES[1].0,
            Value::Array(vec![formatting_row(&[]), true.into()]),
        )],
        false,
    );
    let valid = fixture.path("Valid.plist");
    write_preset(
        &valid,
        &[(
            LAYOUT_FAMILIES[2].0,
            Value::Array(vec![formatting_row(&[
                ("SCRUnknownFontKey", "Unsupported font".into()),
                ("SCRIncludeTextKey", true.into()),
            ])]),
        )],
        false,
    );
    let source = inventory(&fixture.0);
    let mut settings = CompileSettings::default();
    let original = settings.clone();
    let error = CustomFormat::read_legacy_preset(&invalid_family)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("array") && error.contains("Folders"),
        "{error}"
    );
    let error = CustomFormat::read_legacy_preset(&invalid_row)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("dictionary") && error.contains("Text Groups, level 2"),
        "{error}"
    );
    let canceled = CustomFormat::read_legacy_preset(&valid).unwrap();
    assert_eq!(
        canceled.legacy_options.unwrap().unsupported,
        ["Text (Level 1+): SCRUnknownFontKey"]
    );
    assert_eq!(settings, original);
    let saved = CustomFormat::read_legacy_preset(&valid).unwrap();
    assert_eq!(saved.section_layouts.len(), 1);
    settings
        .store_custom_format(None, CustomFormatScope::Project, saved)
        .unwrap();
    assert_eq!(
        settings.custom_formats(CustomFormatScope::Project).count(),
        1
    );
    assert_eq!(settings.custom_format(), original.custom_format());
    assert_eq!(settings.format, original.format);
    assert_eq!(inventory(&fixture.0), source);
}

fn affix_layout(title: bool, body: bool, prefix: &str, suffix: &str) -> Value {
    formatting_row(&[
        ("SCRIncludeTitlesKey", title.into()),
        ("SCRIncludeTextKey", body.into()),
        ("SCRTitlePrefixKey", prefix.into()),
        ("SCRTitleSuffixKey", suffix.into()),
    ])
}

fn affix_project(
    fixture: &Fixture,
    rows: impl IntoIterator<Item = (Value, &'static str, &'static str)>,
    output: CompileFormat,
) -> (Project, CompileSettings, crate::compile::CustomFormatKey) {
    use crate::{
        metadata::Choice,
        project::{Item, Kind},
    };
    let (layouts, documents): (Vec<_>, Vec<_>) = rows
        .into_iter()
        .map(|(row, title, text)| (row, (title, text)))
        .unzip();
    let path = fixture.path("Literal Affixes.plist");
    write_preset(&path, &[(LAYOUT_FAMILIES[2].0, layouts.into())], false);
    let mut draft = CustomFormat::read_legacy_preset(&path).unwrap();
    draft.set_output_supported(output, true);
    let layout_ids = draft
        .section_layouts
        .iter()
        .map(|layout| layout.id)
        .collect::<Vec<_>>();
    let mut project = Project::new("Literal Affixes");
    project.items[0].children.clear();
    let mut settings = CompileSettings {
        format: output,
        ..CompileSettings::default()
    };
    let key = settings
        .store_custom_format(None, CustomFormatScope::Project, draft)
        .unwrap();
    assert!(settings.select_custom_format(key));
    assert_eq!(documents.len(), layout_ids.len());
    for ((title, text), layout) in documents.into_iter().zip(layout_ids) {
        let choice = Choice::new(title);
        let mut item = Item::new(title, Kind::Text);
        item.text = text.into();
        item.metadata.section = Some(choice.id);
        settings.set_section_type_layout(choice.id, Some(SectionLayout::Custom(layout)));
        project.metadata.sections.push(choice);
        project.items[0].children.push(item);
    }
    (project, settings, key)
}

fn affix_plain(
    fixture: &Fixture,
    project: &Project,
    settings: &CompileSettings,
    exclude: Option<&str>,
) -> String {
    let sections = project.items[0]
        .children
        .iter()
        .filter(|item| exclude != Some(item.title.as_str()))
        .map(section)
        .collect::<Vec<_>>();
    let path = fixture.path("Affixes.txt");
    settings
        .renderer(project, "Literal Affixes")
        .export_plain_text(&sections, &path)
        .unwrap();
    fs::read_to_string(path).unwrap()
}

#[test]
fn cah_t01_import_assign_and_compile_literal_affixes() {
    let fixture = Fixture::new();
    let (project, settings, _) = affix_project(
        &fixture,
        [
            (
                affix_layout(false, false, "Prefix! ", ""),
                "Hidden One",
                "Omitted 1",
            ),
            (
                affix_layout(false, true, "", "Suffix?"),
                "Hidden Two",
                "Included 2",
            ),
            (
                affix_layout(false, false, "Left:  ", " .Right"),
                "Hidden Three",
                "Omitted 3",
            ),
            (
                affix_layout(true, false, "[ ", " ]"),
                "Visible Four",
                "Omitted 4",
            ),
        ],
        CompileFormat::PlainText,
    );
    let output = affix_plain(&fixture, &project, &settings, None);
    assert_eq!(
        output,
        "Prefix! \n\nSuffix?\n\nIncluded 2\n\nLeft:   .Right\n\n[ Visible Four ]"
    );
}

#[test]
fn cah_t02_blank_layout_contributes_no_boundary() {
    let fixture = Fixture::new();
    let (project, mut settings, key) = affix_project(
        &fixture,
        [
            (affix_layout(false, false, "First", ""), "First heading", ""),
            (affix_layout(false, false, "", ""), "Blank", "Excluded body"),
            (
                affix_layout(false, false, "", "Middle"),
                "Middle heading",
                "",
            ),
            (affix_layout(false, true, "", ""), "Last", "Last body"),
        ],
        CompileFormat::PlainText,
    );
    let mut draft = settings
        .custom_formats(CustomFormatScope::Project)
        .next()
        .unwrap()
        .clone();
    for (layout, before) in draft
        .section_layouts
        .iter_mut()
        .zip(["FIRST", "BLANK", "MIDDLE", "LAST"])
    {
        layout.separators = Some(SectionSeparatorSet {
            before: SectionSeparator::Custom(before.into()),
            ..SectionSeparatorSet::default()
        });
    }
    settings
        .store_custom_format(Some(key), CustomFormatScope::Project, draft)
        .unwrap();
    settings.normalize_custom_selection();
    let all = affix_plain(&fixture, &project, &settings, None);
    assert_eq!(all, "First\nMIDDLE\nMiddle\nLAST\nLast body");
    assert_eq!(
        all,
        affix_plain(&fixture, &project, &settings, Some("Blank"))
    );
    settings.section_separators = None;
    let all = affix_plain(&fixture, &project, &settings, None);
    assert_eq!(all, "First\nMiddle\nLast body");
    assert_eq!(
        all,
        affix_plain(&fixture, &project, &settings, Some("Blank"))
    );
}

#[test]
fn cah_t03_rtf_and_epub_headings_keep_style_and_navigation() {
    use crate::compile::{EbookSeparator, LayoutSeparators};
    use std::process::Command;

    let fixture = Fixture::new();
    let (project, mut settings, key) = affix_project(
        &fixture,
        [
            (
                affix_layout(false, false, "Prefix heading", ""),
                "Opening Binder",
                "",
            ),
            (
                affix_layout(false, false, "", ""),
                "Silent Binder",
                "Excluded body",
            ),
            (
                affix_layout(false, true, "Left  ", " right"),
                "Joined Binder",
                "Following body",
            ),
            (
                affix_layout(true, true, "Title [", "]"),
                "Control Binder",
                "Control body",
            ),
        ],
        CompileFormat::Rtf,
    );
    let sections = || project.items[0].children.iter().map(section);
    let rtf = fixture.path("Affixes.rtf");
    settings
        .export_rtf_with_author_defaults(&project, sections(), "Literal Affixes", None, &rtf)
        .unwrap();
    let bytes = fs::read_to_string(&rtf).unwrap();
    for title in ["Prefix heading", "Left   right", "Title [Control Binder]"] {
        let paragraph = bytes.lines().find(|line| {
            line.starts_with(r"\pard\plain\f0\fs32\b\outlinelevel0 ") && line.contains(title)
        });
        assert!(
            paragraph.is_some(),
            "Missing RTF heading {title:?}: {bytes}"
        );
    }
    #[cfg(target_os = "macos")]
    {
        let result = Command::new("/usr/bin/textutil")
            .args(["-convert", "txt", "-stdout"])
            .arg(&rtf)
            .output()
            .unwrap();
        assert!(result.status.success(), "{:?}", result.stderr);
        assert_eq!(
            String::from_utf8(result.stdout).unwrap().trim_end(),
            "Prefix heading\nLeft   right\nFollowing body\nTitle [Control Binder]\nControl body"
        );
    }

    let mut draft = settings
        .custom_formats(CustomFormatScope::Project)
        .next()
        .unwrap()
        .clone();
    draft.set_output_supported(CompileFormat::Ebook, true);
    settings
        .store_custom_format(Some(key), CustomFormatScope::Project, draft)
        .unwrap();
    settings.switch_output(CompileFormat::Ebook);
    assert!(settings.select_custom_format(key));
    let join_layout = SectionLayout::Custom(settings.custom_section_layouts()[2].id);
    settings.ebook_separators.layouts.insert(
        join_layout,
        LayoutSeparators {
            before: Some(EbookSeparator::SingleReturn),
            ..LayoutSeparators::default()
        },
    );
    let book = fixture.path("Affixes.epub");
    settings
        .export_ebook(&project, sections(), "Literal Affixes", &book)
        .unwrap();
    let entry = |path: &str| {
        let output = Command::new("/usr/bin/unzip")
            .arg("-p")
            .arg(&book)
            .arg(path)
            .output()
            .unwrap();
        assert!(output.status.success(), "{path}: {:?}", output.stderr);
        String::from_utf8(output.stdout).unwrap()
    };
    let chapter = |path: &str| {
        let xml = entry(path);
        let parsed = roxmltree::Document::parse(&xml).unwrap();
        parsed
            .descendants()
            .filter(|node| node.is_element() && matches!(node.tag_name().name(), "h1" | "h2" | "p"))
            .filter_map(|node| Some((node.tag_name().name().to_owned(), node.text()?.to_owned())))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        chapter("EPUB/chapter-1.xhtml"),
        [
            ("h1", "Prefix heading"),
            ("h2", "Left   right"),
            ("p", "Following body")
        ]
        .map(|(tag, value)| (tag.to_owned(), value.to_owned()))
    );
    assert_eq!(
        chapter("EPUB/chapter-2.xhtml"),
        [("h1", "Title [Control Binder]"), ("p", "Control body")]
            .map(|(tag, value)| (tag.to_owned(), value.to_owned()))
    );
    let nav = entry("EPUB/contents.xhtml");
    assert!(
        nav.contains(r#"<a href="chapter-1.xhtml">Opening Binder</a>"#),
        "{nav}"
    );
    assert!(
        nav.contains(r#"<a href="chapter-2.xhtml">Title [Control Binder]</a>"#),
        "{nav}"
    );
    assert!(!nav.contains("Joined Binder"), "{nav}");
    assert!(!nav.contains("Silent Binder"), "{nav}");
    assert!(entry("EPUB/chapter-1.xhtml").contains(r#"style="white-space: pre-wrap""#));
}

#[test]
fn cah_t04_cancel_and_save_independent_affix_edits() {
    let fixture = Fixture::new();
    let (mut project, settings, key) = affix_project(
        &fixture,
        [(
            affix_layout(false, false, "Prefix ", "Suffix"),
            "Hidden Binder",
            "Hidden body",
        )],
        CompileFormat::PlainText,
    );
    let path = fixture.path("Project.scribbler");
    project.compile_settings = Some(settings);
    project.write(&path).unwrap();
    let mut reopened = Project::read(&path).unwrap();
    let mut settings = reopened.compile_settings.take().unwrap();
    settings.normalize_custom_selection();
    let mut edited = settings
        .custom_formats(CustomFormatScope::Project)
        .next()
        .unwrap()
        .clone();
    edited.section_layouts[0].title_prefix.clear();
    drop(edited);
    assert_eq!(
        affix_plain(&fixture, &reopened, &settings, None),
        "Prefix Suffix"
    );
    let mut edited = settings
        .custom_formats(CustomFormatScope::Project)
        .next()
        .unwrap()
        .clone();
    edited.section_layouts[0].title_prefix.clear();
    settings
        .store_custom_format(Some(key), CustomFormatScope::Project, edited)
        .unwrap();
    reopened.compile_settings = Some(settings);
    reopened.write(&path).unwrap();
    let reopened = Project::read(&path).unwrap();
    let mut settings = reopened.compile_settings.clone().unwrap();
    settings.normalize_custom_selection();
    assert!(!settings.custom_section_layouts()[0].include_title);
    assert_eq!(affix_plain(&fixture, &reopened, &settings, None), "Suffix");
}

mod heading_case;

mod run_in_headings;

mod lcfo;

mod opening_words;
