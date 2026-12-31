#![cfg(target_os = "macos")]

use std::{collections::BTreeMap, fs, path::PathBuf};

use super::*;
use crate::{
    interchange::open_scrivener_with_warnings,
    project::Project,
    rich_text::{ParagraphAlignment, RichText},
};

const PARA: &str = "Font Paragraph";
const CHAR: &str = "Inline Emphasis";
const COMBINED: &str = "Combined";
const TABLE: &str = r#"<Styles>
<Style ID="para" Name="Font Paragraph" Type="Para"><Format><![CDATA[{\rtf1\ansi\qc P}]]></Format><Next>combined</Next></Style>
<Style ID="inline" Name="Inline Emphasis" Type="Char"><Format><![CDATA[{\rtf1\ansi{\fonttbl{\f0 Times New Roman;}}\f0\fs34\b I}]]></Format></Style>
<Style ID="combined" Name="Combined" Type="Para+Char"><Format><![CDATA[{\rtf1\ansi\qr\i C}]]></Format><Next>missing</Next></Style>
</Styles>"#;

struct Fixture {
    directory: PathBuf,
    package: PathBuf,
    manifest: PathBuf,
    before: BTreeMap<PathBuf, Option<Vec<u8>>>,
}

impl Fixture {
    fn new(table: Option<&str>, documents: &[(&str, Option<&[u8]>)]) -> Self {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("nsi-{}", Uuid::new_v4()));
        let package = directory.join("Fixture.scriv");
        let manifest = package.join("Fixture.scrivx");
        let data = package.join("Files/Data");
        fs::create_dir_all(&data).unwrap();
        if let Some(table) = table {
            fs::write(package.join("Files/styles.xml"), table).unwrap();
        }
        let documents: String = documents
            .iter()
            .enumerate()
            .map(|(index, (body, styles))| {
                let id = Uuid::new_v4();
                let path = data.join(id.to_string());
                fs::create_dir(&path).unwrap();
                fs::write(path.join("content.rtf"), format!(r"{{\rtf1\ansi {body}}}")).unwrap();
                if let Some(styles) = styles {
                    fs::write(path.join("content.styles"), styles).unwrap();
                }
                format!(
                    r#"<BinderItem UUID="{id}" Type="Text"><Title>Doc {index}</Title></BinderItem>"#
                )
            })
            .collect();
        fs::write(&manifest, format!(r#"<ScrivenerProject Version="2.0"><Binder>
<BinderItem UUID="{}" Type="DraftFolder"><Title>Draft</Title><Children>{documents}</Children></BinderItem>
<BinderItem UUID="{}" Type="ResearchFolder"><Title>Research</Title></BinderItem>
<BinderItem UUID="{}" Type="TrashFolder"><Title>Trash</Title></BinderItem>
</Binder></ScrivenerProject>"#, Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4())).unwrap();
        let before = inventory(&package);
        Self {
            directory,
            package,
            manifest,
            before,
        }
    }

    fn open(&self, source: &Path) -> Project {
        open_scrivener_with_warnings(source).unwrap().project
    }

    fn reopen(&self, project: &Project) -> Project {
        let output = self
            .directory
            .join(format!("{}.scbr", Uuid::new_v4()));
        project.write(&output).unwrap();
        let project = Project::read(&output).unwrap();
        assert_eq!(inventory(&self.package), self.before);
        project
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn inventory(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    fn walk(root: &Path, path: &Path, result: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
        for entry in fs::read_dir(path).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let relative = path.strip_prefix(root).unwrap().to_owned();
            if entry.file_type().unwrap().is_dir() {
                result.insert(relative, None);
                walk(root, &path, result);
            } else {
                result.insert(relative, Some(fs::read(path).unwrap()));
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(root, root, &mut files);
    files
}

fn doc(project: &Project, index: usize) -> &Item {
    &project.items[0].children[index]
}

fn rich(project: &Project, index: usize) -> &RichText {
    doc(project, index).rich_text.as_ref().unwrap()
}

#[test]
fn nsi_t01_package_and_manifest_restore_editable_styles() {
    let fixture = Fixture::new(
        Some(TABLE),
        &[
            ("<$Scr_Ps::0>First<!$Scr_Ps::0>", Some(b"para")),
            ("<$Scr_Cs::0>Second<!$Scr_Cs::0>", Some(b"inline")),
            ("<$Scr_Ps::0>Third<!$Scr_Ps::0>", Some(b"combined")),
        ],
    );
    let mut previous = None;
    for path in [&fixture.package, &fixture.manifest] {
        let mut project = fixture.open(path);
        let styles = &project.formatting.styles;
        assert_eq!(
            styles
                .iter()
                .map(|style| (style.name.as_str(), style.kind))
                .collect::<Vec<_>>(),
            [
                (PARA, StyleKind::Paragraph),
                (CHAR, StyleKind::Character),
                (COMBINED, StyleKind::ParagraphAndCharacter),
            ]
        );
        assert_eq!(
            styles[0].paragraph.as_ref().unwrap().alignment,
            ParagraphAlignment::Center
        );
        assert!(styles[1].format.bold);
        assert_eq!(styles[1].font.as_ref().unwrap().half_points, 34);
        assert_eq!(
            styles[2].paragraph.as_ref().unwrap().alignment,
            ParagraphAlignment::Right
        );
        assert!(styles[2].format.italic);
        assert_eq!(styles[0].next_style, Some(styles[2].id));
        assert_eq!(styles[2].next_style, None);
        if let Some(previous) = &previous {
            assert_eq!(&project.formatting, previous);
        }
        let [para, inline, combined] = [styles[0].id, styles[1].id, styles[2].id];
        assert_eq!(
            rich(&project, 0).format_at(0).paragraph_named_style,
            Some(para)
        );
        assert_eq!(rich(&project, 1).format_at(0).named_style, Some(inline));
        assert_eq!(
            rich(&project, 2).format_at(0).paragraph_named_style,
            Some(combined)
        );
        let mut added = Item::new("Added", crate::project::Kind::Text);
        added.text = "Apply text".into();
        let mut applied = RichText::default();
        assert!(
            project
                .formatting
                .apply_style(inline, &mut applied, &added.text, 6..10)
        );
        assert!(
            project
                .formatting
                .apply_style(combined, &mut applied, &added.text, 0..0)
        );
        added.rich_text = Some(applied);
        project.items[0].children.push(added);
        let reopened = fixture.reopen(&project);
        assert_eq!(project.formatting, reopened.formatting);
        assert_eq!(rich(&reopened, 3).format_at(6).named_style, Some(inline));
        assert_eq!(
            rich(&reopened, 3).format_at(6).paragraph_named_style,
            Some(combined)
        );
        for index in 0..4 {
            assert_eq!(doc(&project, index).text, doc(&reopened, index).text);
            assert_eq!(rich(&project, index), rich(&reopened, index));
        }
        previous = Some(reopened.formatting);
    }
}

#[test]
fn nsi_t02_local_reference_order_and_duplicate_names_preserve_identity_after_rename() {
    let styles = r#"<Styles><Style ID="a" Name="Same" Type="Char"/><Style ID="b" Name="Same" Type="Char"/></Styles>"#;
    let source =
        "<$Scr_Cs::0>one<!$Scr_Cs::0> <$Scr_Cs::1>two<!$Scr_Cs::1> <$Scr_Cs::0>three<!$Scr_Cs::0>";
    let fixture = Fixture::new(
        Some(styles),
        &[(source, Some(b"a,b")), (source, Some(b"b,a"))],
    );
    let mut project = fixture.open(&fixture.package);
    let a = project.formatting.styles[0].id;
    let b = project.formatting.styles[1].id;
    assert_ne!(a, b);
    project.formatting.styles[0].name = "Renamed".into();
    project.formatting.styles.swap(0, 1);
    project.items[0].children.swap(0, 1);
    let project = fixture.reopen(&project);
    assert_eq!(project.formatting.styles[0].name, "Same");
    assert_eq!(project.formatting.styles[1].name, "Renamed");
    for (document, identities) in [(0, [b, a, b]), (1, [a, b, a])] {
        assert_eq!(doc(&project, document).text, "one two three");
        for (offset, identity) in [0, 4, 8].into_iter().zip(identities) {
            assert_eq!(
                rich(&project, document).format_at(offset).named_style,
                Some(identity)
            );
        }
    }
}

#[test]
fn nsi_t03_overlapping_styles_cover_exact_decoded_ranges() {
    let fixture = Fixture::new(
        Some(TABLE),
        &[(
            r"first <$Scr_Ps::0>middle <$Scr_Cs::1>caf\u233?<!$Scr_Cs::1> end\par <!$Scr_Ps::0><$Scr_Cs::1>\u945?{\i \u946?}<!$Scr_Cs::1> next",
            Some(b"combined,inline"),
        )],
    );
    let project = fixture.reopen(&fixture.open(&fixture.package));
    let text = &doc(&project, 0).text;
    assert_eq!(text, "first middle café end\nαβ next");
    let combined = project.formatting.styles[2].id;
    let inline = project.formatting.styles[1].id;
    let first = text.find("café").unwrap();
    let next = text.find("αβ").unwrap();
    let rich = rich(&project, 0);
    for (at, character) in text.char_indices() {
        let format = rich.format_at(at);
        assert_eq!(
            format.paragraph_named_style,
            (at < next).then_some(combined),
            "{character} at {at}"
        );
        assert_eq!(
            format.named_style,
            ((first..first + "café".len()).contains(&at)
                || (next..next + "αβ".len()).contains(&at))
            .then_some(inline),
            "{character} at {at}"
        );
    }
}

#[test]
fn nsi_t04_definition_does_not_overwrite_rtf_formatting_or_heading() {
    let table = r#"<Styles><Style ID="inline" Name="Inline Emphasis" Type="Char"><Format><![CDATA[
{\rtf1\ansi{\fonttbl{\f0 Courier;}{\f1 Times New Roman;}}{\f0\fs18 <$Scr_H::3>}{\f1\fs34\b Authored}{\f0\fs18 <!$Scr_H::3>}}
]]></Format></Style></Styles>"#;
    let fixture = Fixture::new(
        Some(table),
        &[(
            r"{\fonttbl{\f0 Courier;}}\f0\fs22 <$Scr_H::3><$Scr_Cs::0>body {\i direct} body<!$Scr_Cs::0><!$Scr_H::3>",
            Some(b"inline"),
        )],
    );
    let mut project = fixture.open(&fixture.manifest);
    let definition = &project.formatting.styles[0];
    let expected_sample = br"{\rtf1\ansi{\fonttbl{\f0 Times New Roman;}}\f0\fs34\b Authored}";
    let (_, expected_rich) = super::super::macos_rtf::read(expected_sample).unwrap();
    let expected_rich = expected_rich.unwrap();
    let expected_font = &expected_rich.fonts()[0].format;
    assert_eq!(expected_font.half_points, 34);
    assert_eq!(definition.font.as_ref(), Some(expected_font));
    assert!(definition.format.bold);
    assert_eq!(definition.format.heading_level, None);

    let mut added = Item::new("New text", crate::project::Kind::Text);
    added.text = "New sample".into();
    assert!(project.formatting.apply_style(
        definition.id,
        added.rich_text.get_or_insert_with(Default::default),
        &added.text,
        0..added.text.len(),
    ));
    project.items[0].children.push(added);
    let reopened = fixture.reopen(&project);
    for project in [&project, &reopened] {
        assert_eq!(doc(project, 0).text, "body direct body");
        let rich = rich(project, 0);
        for (byte, italic) in [(0, false), (5, true), (12, false)] {
            let format = rich.format_at(byte);
            assert_eq!(format.named_style, Some(project.formatting.styles[0].id));
            assert_eq!(format.heading_level, Some(3));
            assert_eq!(format.italic, italic);
            assert!(!format.bold);
        }
        let applied = doc(project, 1).rich_text.as_ref().unwrap();
        assert_eq!(&applied.fonts()[0].format, expected_font);
        assert!(applied.format_at(0).bold);
        assert_eq!(
            applied.format_at(0).named_style,
            Some(project.formatting.styles[0].id)
        );
        assert_eq!(applied.format_at(0).heading_level, None);

        assert_eq!(rich.fonts()[0].format.half_points, 22);
        assert_ne!(
            rich.fonts()[0].format.family,
            project.formatting.styles[0].font.as_ref().unwrap().family
        );
    }
}

#[test]
fn nsi_t05_missing_and_unresolved_slots_do_not_shift_valid_references() {
    let text = r"<$Scr_Cs::0>{\b Left}<!$Scr_Cs::0> <$Scr_Cs::1>{\i Center}<!$Scr_Cs::1> <$Scr_Cs::8>{\ul Right}<!$Scr_Cs::8>";
    let fixture = Fixture::new(
        Some(TABLE),
        &[
            (text, Some(b"unknown,inline")),
            (text, None),
            (text, Some(b"inline,\xff")),
            (text, Some(b",inline")),
        ],
    );
    let project = fixture.reopen(&fixture.open(&fixture.package));
    let inline = project.formatting.styles[1].id;
    for index in 0..4 {
        assert_eq!(doc(&project, index).text, "Left Center Right");
        let rich = rich(&project, index);
        let left = rich.format_at(0);
        let center = rich.format_at(5);
        let right = rich.format_at(12);
        assert!(left.bold && center.italic && right.underline);
        assert_eq!(left.named_style, None);
        assert_eq!(
            center.named_style,
            [0, 3].contains(&index).then_some(inline)
        );
        assert_eq!(right.named_style, None);
    }
}

#[test]
fn nsi_t06_unavailable_definition_table_never_blocks_readable_rtf() {
    for table in [None, Some(""), Some("<Styles><Style Name='Incomplete'>")] {
        let fixture = Fixture::new(
            table,
            &[(
                r"<$Scr_Cs::0>{\b Keeps formatting}<!$Scr_Cs::0>",
                Some(b"inline"),
            )],
        );
        let project = fixture.reopen(&fixture.open(&fixture.manifest));
        assert!(project.formatting.styles.is_empty());
        assert_eq!(doc(&project, 0).text, "Keeps formatting");
        assert!(rich(&project, 0).format_at(0).bold);
        assert_eq!(rich(&project, 0).format_at(0).named_style, None);
        let detached = fixture.directory.join("Detached.scrivx");
        fs::copy(&fixture.manifest, &detached).unwrap();
        let Err(error) = open_scrivener_with_warnings(&detached) else {
            panic!("detached manifest opened");
        };
        assert!(error.to_string().contains("accompanying Files directory"));
    }
}

#[test]
fn nsi_t07_malformed_and_unmatched_markers_stay_literal_while_later_pairs_recover() {
    let body = "before <$Scr_Cs::8>keep <$Scr_Cs::x>ordinary <$Scr_Ps::0>paragraph <$Scr_Cs::1>inline<!$Scr_Cs::1><!$Scr_Ps::0> after";
    let fixture = Fixture::new(Some(TABLE), &[(body, Some(b"combined,inline"))]);
    let project = fixture.reopen(&fixture.open(&fixture.package));
    let text = &doc(&project, 0).text;
    assert_eq!(
        text,
        "before <$Scr_Cs::8>keep <$Scr_Cs::x>ordinary paragraph inline after"
    );
    let rich = rich(&project, 0);
    let inline = text.find("inline").unwrap();
    assert_eq!(
        rich.format_at(text.find("ordinary").unwrap()).named_style,
        None
    );
    assert_eq!(
        rich.format_at(inline).named_style,
        Some(project.formatting.styles[1].id)
    );
    assert_eq!(
        rich.format_at(inline).paragraph_named_style,
        Some(project.formatting.styles[2].id)
    );
    assert_eq!(
        rich.format_at(text.find("after").unwrap())
            .paragraph_named_style,
        None
    );
}
