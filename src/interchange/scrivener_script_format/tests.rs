use super::*;
use crate::{interchange::import_scrivener_with_warnings, project::Project};
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};
use uuid::Uuid;

const HEADER: &str = r#"<ScrivenerScriptFormat Version="1.0"><Name>Studio Draft</Name>"#;
const ROLES: &str = r#"<Element>
 <Title>Cue</Title><KeyEquivalent>Q</KeyEquivalent>
 <CharacterFormat><Font Size="12">Courier</Font><Bold>Yes</Bold></CharacterFormat>
 <ParagraphFormat><Indent>18</Indent><FirstLineIndent>24</FirstLineIndent><FirstTab>36</FirstTab></ParagraphFormat>
 <NextElement>Speech</NextElement><NextElementOnEmptyLineTab>Beat</NextElementOnEmptyLineTab>
 <NextElementOnTabAfterTyping>Cue</NextElementOnTabAfterTyping>
 <EmptyLineTabInsertsText>No</EmptyLineTabInsertsText><TextToInsertOnEmptyLineTab>(unused)</TextToInsertOnEmptyLineTab>
</Element><Element>
 <Title>Speech</Title><KeyEquivalent>S</KeyEquivalent>
 <ParagraphFormat><Indent>36</Indent><FirstTab>72</FirstTab></ParagraphFormat>
 <NextElement>Beat</NextElement><NextElementOnEmptyLineTab>Speech</NextElementOnEmptyLineTab>
 <NextElementOnTabAfterTyping>Speech</NextElementOnTabAfterTyping>
 <EmptyLineTabInsertsText>Yes</EmptyLineTabInsertsText><TextToInsertOnEmptyLineTab>(:&#9;)</TextToInsertOnEmptyLineTab>
 <TextToInsertOnTab>( )</TextToInsertOnTab>
</Element><Element>
 <Title>Beat</Title><KeyEquivalent>B</KeyEquivalent>
 <ParagraphFormat><Indent>54</Indent><FirstTab>108</FirstTab></ParagraphFormat>
 <NextElement>Cue</NextElement><NextElementOnEmptyLineTab>Beat</NextElementOnEmptyLineTab>
 <NextElementOnTabAfterTyping>Cue</NextElementOnTabAfterTyping>
 <EmptyLineTabInsertsText>Yes</EmptyLineTabInsertsText><TextToInsertOnEmptyLineTab>()</TextToInsertOnEmptyLineTab>
 <TextToInsertOnTab>[x]</TextToInsertOnTab>
</Element>"#;
const SCRIPT_RTF: &[u8] =
    br"{\rtf1\ansi\deff0{\fonttbl{\f0 Courier;}}\pard\li360\fi120\tx720 Cue line.\par
\pard\li720\tx1440 Speech line.\par
\pard\li1080\tx2160 Beat line.\par
\pard\li330 Off format.}";

struct Fixture {
    temp: PathBuf,
    root: PathBuf,
    manifest: PathBuf,
    format: PathBuf,
    files: Vec<PathBuf>,
    script: Uuid,
    prose: Uuid,
    empty: Uuid,
}

impl Fixture {
    fn new() -> Self {
        let temp = std::env::temp_dir().join(format!("scribbler-custom-script-{}", Uuid::new_v4()));
        let root = temp.join("Fixture.scriv");
        let manifest = root.join("Fixture.scrivx");
        let format = root.join("Settings/scriptformat.xml");
        let data = root.join("Files/Data");
        let [draft, research, trash, script, prose, empty] =
            std::array::from_fn(|_| Uuid::new_v4());
        fs::create_dir_all(format.parent().unwrap()).unwrap();
        let mut files = vec![manifest.clone()];
        for item in [script, prose] {
            let directory = data.join(item.to_string());
            fs::create_dir_all(&directory).unwrap();
            let content = directory.join("content.rtf");
            fs::write(&content, SCRIPT_RTF).unwrap();
            files.push(content);
        }
        fs::write(&manifest, format!(
            r#"<ScrivenerProject Version="2.0"><Binder>
<BinderItem UUID="{draft}" Type="DraftFolder"><Children>
<BinderItem UUID="{script}" Type="Text"><Title>Script</Title><TextSettings><TextMode>Script</TextMode></TextSettings></BinderItem>
<BinderItem UUID="{prose}" Type="Text"><Title>Prose</Title></BinderItem>
<BinderItem UUID="{empty}" Type="Text"><Title>Empty</Title><TextSettings><TextMode>Script</TextMode></TextSettings></BinderItem>
</Children></BinderItem><BinderItem UUID="{research}" Type="ResearchFolder"/>
<BinderItem UUID="{trash}" Type="TrashFolder"/>
</Binder></ScrivenerProject>"#
        )).unwrap();
        Self {
            temp,
            root,
            manifest,
            format,
            files,
            script,
            prose,
            empty,
        }
    }

    fn hash_source(&self) -> Vec<Vec<u8>> {
        self.files
            .iter()
            .chain(self.format.is_file().then_some(&self.format))
            .map(|path| Sha256::digest(fs::read(path).unwrap()).to_vec())
            .collect()
    }

    fn round_trip(&self, check: impl Fn(&Project, &[String])) {
        let hashes = self.hash_source();
        for (index, input) in [&self.root, &self.manifest].into_iter().enumerate() {
            let import = import_scrivener_with_warnings(input).unwrap();
            check(&import.project, &import.warnings);
            let output = self.temp.join(format!("Converted-{index}.scbr"));
            import.project.write(&output).unwrap();
            let reopened = Project::read(output).unwrap();
            check(&reopened, &import.warnings);
            assert_eq!(reopened.items, import.project.items);
            assert_eq!(reopened.script_format, import.project.script_format);
            assert_eq!(self.hash_source(), hashes);
        }
    }

    fn check_documents(&self, project: &Project) {
        let script = project.get(self.script).unwrap();
        let prose = project.get(self.prose).unwrap();
        let empty = project.get(self.empty).unwrap();
        assert!(script.script_mode());
        assert!(empty.script_mode());
        assert!(empty.text.is_empty());
        assert!(!prose.script_mode());
        assert_eq!(
            script.text,
            "Cue line.\nSpeech line.\nBeat line.\nOff format."
        );
        assert_eq!(script.text, prose.text);
        assert_eq!(script.rich_text, prose.rich_text);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.temp);
    }
}

#[test]
fn ssfi_t02_imports_custom_roles_rules_and_literal_markers() {
    let fixture = Fixture::new();
    fs::write(
        &fixture.format,
        format!("{HEADER}<Units>Points</Units><ScriptElements>{ROLES}</ScriptElements></ScrivenerScriptFormat>"),
    )
    .unwrap();
    let cue = Element::Custom(0);
    let speech = Element::Custom(1);
    let beat = Element::Custom(2);
    fixture.round_trip(|project, warnings| {
        assert!(warnings.is_empty(), "{warnings:?}");
        fixture.check_documents(project);
        let format = project.script_format.as_ref().unwrap();
        assert_eq!(format.ordered_elements(), &[cue, speech, beat]);
        let cue_rules = format.element(cue);
        assert_eq!(
            (cue_rules.enter, cue_rules.tab, cue_rules.tab_after_text),
            (speech, beat, Some(cue))
        );
        assert_eq!(cue_rules.empty_tab_action(), EmptyTabAction::GoTo);
        assert_eq!(cue_rules.empty_tab_insert, "unused");
        let speech_rules = format.element(speech);
        assert_eq!(speech_rules.empty_tab_action(), EmptyTabAction::Insert);
        assert_eq!(speech_rules.empty_tab_insert, ":\t");
        assert_eq!(speech_rules.populated_tab_insert, " ");
        let beat_rules = format.element(beat);
        assert_eq!(beat_rules.empty_tab_action(), EmptyTabAction::Insert);
        assert_eq!(beat_rules.empty_tab_insert, "");
        assert_eq!(beat_rules.populated_tab_insert, "x");
        let paragraph = format.paragraph_format(cue);
        assert_eq!(paragraph.left_inset_twips, 360);
        assert_eq!(paragraph.first_line_offset_twips, 120);
        assert_eq!(paragraph.left_tab_stop_twips, Some(720));
        let item = project.get(fixture.script).unwrap();
        let document = item.script.as_ref().unwrap();
        assert_eq!(
            (0..4).map(|index| document.kind(index)).collect::<Vec<_>>(),
            [cue, speech, beat, Element::GeneralText]
        );
        assert_eq!(format.name(), "Studio Draft");
        assert_eq!(
            [cue, speech, beat].map(|role| (format.label(role), format.shortcut(role))),
            [
                ("Cue", Some('Q')),
                ("Speech", Some('S')),
                ("Beat", Some('B'))
            ]
        );
        let style = &format.custom_element(cue).unwrap().details;
        assert_eq!(style.font_family.as_deref(), Some("Courier"));
        assert_eq!(style.font_size_half_points, Some(24));
        assert!(style.bold);
    });
}

#[test]
fn ssfi_t03_recovers_missing_or_invalid_formats_and_normalizes_units() {
    let fixture = Fixture::new();
    for (source, warning) in [
        (None, false),
        (Some("not XML or a supported legacy format"), true),
        (
            Some("<ScrivenerScriptFormat><ScriptElements/></ScrivenerScriptFormat>"),
            true,
        ),
    ] {
        if let Some(source) = source {
            fs::write(&fixture.format, source).unwrap();
        }
        fixture.round_trip(|project, warnings| {
            fixture.check_documents(project);
            assert!(project.script_format.is_none());
            assert_eq!(
                warnings
                    .iter()
                    .any(|warning| warning.contains("Using Screenplay")),
                warning
            );
        });
    }

    let mut geometries = Vec::new();
    for (units, indent, first_line, tab) in [
        ("Inches", "0.25", "0.25", "1.5"),
        ("CM", "0.635", "0.635", "3.81"),
        ("Points", "18", "18", "108"),
    ] {
        fs::write(
            &fixture.format,
            format!(r#"{HEADER}<Units>{units}</Units><ScriptElements><Element><Title>Cue</Title>
<ParagraphFormat><Indent>{indent}</Indent><FirstLineIndent>{first_line}</FirstLineIndent><FirstTab>{tab}</FirstTab></ParagraphFormat>
<NextElement>Absent</NextElement><NextElementOnEmptyLineTab>Speech</NextElementOnEmptyLineTab>
</Element><Element><Title>Speech</Title></Element></ScriptElements></ScrivenerScriptFormat>"#),
        ).unwrap();
        fixture.round_trip(|project, warnings| {
            fixture.check_documents(project);
            let custom = project.script_format.as_ref().unwrap();
            let cue = Element::Custom(0);
            assert_eq!(custom.element(cue).enter, cue);
            assert_eq!(custom.element(cue).tab, Element::Custom(1));
            assert!(
                warnings
                    .iter()
                    .any(|warning| warning.contains("NextElement") && warning.contains("Cue"))
            );
            let paragraph = custom.paragraph_format(cue);
            assert_eq!(paragraph.left_inset_twips, 360);
            assert_eq!(paragraph.first_line_offset_twips, 0);
            assert_eq!(paragraph.left_tab_stop_twips, Some(2160));
        });
        geometries.push(
            import_scrivener_with_warnings(&fixture.root)
                .unwrap()
                .project
                .script_format
                .unwrap()
                .paragraph_format(Element::Custom(0)),
        );
    }
    assert!(geometries.windows(2).all(|pair| pair[0] == pair[1]));
}

#[test]
fn ssfi_t03_rejects_symlinked_optional_format_without_reading_target() {
    use std::os::unix::fs::symlink;

    let fixture = Fixture::new();
    let outside = fixture.temp.join("Outside.xml");
    let content =
        format!("{HEADER}<ScriptElements>{ROLES}</ScriptElements></ScrivenerScriptFormat>");
    fs::write(&outside, &content).unwrap();
    symlink(&outside, &fixture.format).unwrap();
    fixture.round_trip(|project, warnings| {
        fixture.check_documents(project);
        assert!(project.script_format.is_none());
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("symbolic link"))
        );
    });
    assert_eq!(fs::read_to_string(outside).unwrap(), content);
}

#[test]
fn ssfi_t03_warns_on_oversized_optional_companion() {
    let fixture = Fixture::new();
    fs::File::create(&fixture.format)
        .unwrap()
        .set_len(MAX_FORMAT_BYTES + 1)
        .unwrap();
    fixture.round_trip(|project, warnings| {
        fixture.check_documents(project);
        assert!(project.script_format.is_none());
        assert!(
            warnings
                .iter()
                .any(|warning| warning.contains("supported size"))
        );
    });
}

#[test]
fn ssfi_t03_preserves_first_exact_duplicate_title_and_warns_on_invalid_setting() {
    let mut warnings = Vec::new();
    let format = parse(
        br#"<ScrivenerScriptFormat><ScriptElements>
<Element><Title>First</Title></Element>
<Element><Title>Cue</Title><NextElement>Cue</NextElement>
<ParagraphFormat><Indent>not a number</Indent></ParagraphFormat></Element>
<Element><Title>Cue</Title><NextElement>cue</NextElement>
<TextToInsertOnTab>z</TextToInsertOnTab></Element>
</ScriptElements></ScrivenerScriptFormat>"#,
        &mut warnings,
    )
    .unwrap();
    assert_eq!(format.element(Element::Custom(1)).enter, Element::Custom(1));
    assert_eq!(format.element(Element::Custom(2)).enter, Element::Custom(0));
    assert_eq!(format.element(Element::Custom(2)).populated_tab_insert, "z");
    assert!(warnings.iter().any(|warning| warning.contains("Indent")));
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("NextElement"))
    );
}

#[cfg(target_os = "macos")]
#[test]
fn ssfi_t06_resolves_platform_fonts_at_import() {
    let expected_script = script_font_candidates(platform_korean_spelling())
        .find_map(|name| platform_named_font(name, 24))
        .expect("available script font");
    let expected_user = platform_default_font(true).expect("platform user font");
    let fixture = Fixture::new();
    let present = "Times New Roman";
    let absent = "Uninstalled Fixture Font B9899F";
    assert!(platform_named_font(absent, 38).is_none());
    for (element, expected, warns) in [
        (
            format!(r#"<Font Size="19">{present}</Font>"#),
            FontFormat {
                family: present.into(),
                half_points: 38,
            },
            false,
        ),
        (
            format!(r#"<Font Size="19">{absent}</Font>"#),
            expected_script.clone(),
            true,
        ),
        (String::new(), expected_script, false),
        (
            format!("<Font>{present}</Font>"),
            expected_user.clone(),
            false,
        ),
        (r#"<Font Size="19"/>"#.into(), expected_user, false),
        (
            format!(r#"<Font Name="{present}" Size="19"/>"#),
            FontFormat {
                family: present.into(),
                half_points: 38,
            },
            false,
        ),
        (
            format!(r#"<Font Name="Ignored Alternate" Size="0">{present}</Font>"#),
            FontFormat {
                family: present.into(),
                half_points: 24,
            },
            false,
        ),
        (
            r#"<Font Size="17">HelveticaNeue</Font>"#.into(),
            FontFormat {
                family: "Helvetica Neue".into(),
                half_points: 34,
            },
            false,
        ),
    ] {
        let rows = ROLES.replace(r#"<Font Size="12">Courier</Font>"#, &element);
        fs::write(
            &fixture.format,
            format!("{HEADER}<Units>Points</Units><ScriptElements>{rows}</ScriptElements></ScrivenerScriptFormat>"),
        ).unwrap();
        fixture.round_trip(|project, warnings| {
            let format = project.script_format.as_ref().unwrap();
            let cue = format.custom_element(Element::Custom(0)).unwrap();
            assert_eq!(
                cue.details.font_family.as_deref(),
                Some(expected.family.as_str()),
                "{element}"
            );
            assert_eq!(
                cue.details.font_size_half_points,
                Some(expected.half_points),
                "{element}"
            );
            assert!(cue.details.bold);
            assert_eq!(cue.rules.enter, Element::Custom(1));
            assert_eq!(cue.paragraph.left_inset_twips, 360);
            assert_eq!(warnings.len(), usize::from(warns), "{warnings:?}");
        });
    }
}

#[test]
fn ssfi_t06_script_defaults_prioritize_the_korean_font_only_for_korean() {
    assert_eq!(
        script_font_candidates(false).collect::<Vec<_>>(),
        ["Courier Prime", "Courier", "Courier New"]
    );
    assert_eq!(
        script_font_candidates(true).collect::<Vec<_>>(),
        [
            "Apple SD Gothic Neo",
            "Courier Prime",
            "Courier",
            "Courier New"
        ]
    );
}

#[test]
fn ssfi_t07_foreground_field_accepts_only_rgb_triplets() {
    assert_eq!(
        parse_foreground("0.8 0.2 0.4"),
        Some(Some(TextColor::rgb(204, 51, 102)))
    );
    assert_eq!(parse_foreground("0 0 0"), Some(None));
    for value in [
        "",
        "red",
        "#cc3366",
        "0.8,0.2,0.4",
        "0.8 0.2 0.4 1",
        "0.8\t0.2\t0.4",
    ] {
        assert_eq!(parse_foreground(value), None, "{value:?}");
    }
}

#[test]
fn ssfi_t08_imports_phrase_metadata_through_both_entry_points() {
    let fixture = Fixture::new();
    let phrase = r#"<AutoCompleteList>
        <Completions><Completion NewLineAfter="No">Aster Local</Completion>
        <Completion NewLineAfter="Yes">Aster Line</Completion></Completions>
        <AppendProjectAutoCompleteList>Yes</AppendProjectAutoCompleteList>
        <AutomaticallyAddPhrasesToProjectList>Yes</AutomaticallyAddPhrasesToProjectList>
        <ProjectListAutoCompleteBehavior>InsertTab</ProjectListAutoCompleteBehavior>
        <PhraseStartDelimiter>([[)</PhraseStartDelimiter>
        <PhraseEndDelimiter>(]])</PhraseEndDelimiter>
    </AutoCompleteList>"#;
    let rows = ROLES.replacen("</Element>", &format!("{phrase}</Element>"), 1);
    fs::write(
        &fixture.format,
        format!("{HEADER}<Units>Points</Units><ScriptElements>{rows}</ScriptElements></ScrivenerScriptFormat>"),
    )
    .unwrap();
    fixture.round_trip(|project, warnings| {
        assert!(warnings.is_empty(), "{warnings:?}");
        let format = project.script_format.as_ref().unwrap();
        let rules = &format.element(Element::Custom(0)).completions;
        assert!(rules.include_project);
        assert_eq!(rules.terms, ["Aster Local", "Aster Line"]);
        assert_eq!(rules.action, CompletionAction::Tab);
        let phrase = rules.phrase.as_ref().unwrap();
        assert!(phrase.learn);
        assert_eq!(phrase.start, "[[");
        assert_eq!(phrase.end, "]]");
        assert_eq!(phrase.newline_terms, ["Aster Line"]);
    });
}

#[cfg(target_os = "macos")]
#[test]
fn ssfi_t09_imports_authored_and_role_writing_directions() {
    let fixture = Fixture::new();
    let source = fixture
        .root
        .join(format!("Files/Data/{}/content.rtf", fixture.script));
    let witness = r"LAT 12 {\rtlch \u1488?\u1489?\u1490?} (45) END";
    fs::write(&source, format!(
        r"{{\rtf1\ansi\uc1\pard\ql\li360 {witness}\par\pard\ql\li360\ltrpar {witness}\par\pard\ql\li360\rtlpar {witness}}}"
    )).unwrap();
    fs::write(&fixture.format, format!(
        "{HEADER}<Units>Points</Units><ScriptElements>{}</ScriptElements></ScrivenerScriptFormat>",
        [
            ("Cue", "18", "<WritingDirection>rIgHtToLeFt</WritingDirection>"),
            ("Body", "18", "<WritingDirection>lEfTtOrIgHt</WritingDirection>"),
            ("Absent", "36", ""),
            ("Empty", "40", "<WritingDirection/>"),
            ("Unknown", "44", "<WritingDirection>RTL</WritingDirection>"),
        ].into_iter().map(|(title, indent, direction)| format!(
            "<Element><Title>{title}</Title><ParagraphFormat><Alignment>Natural</Alignment><Indent>{indent}</Indent>{direction}</ParagraphFormat><NextElement>Body</NextElement></Element>"
        )).collect::<String>()
    )).unwrap();

    fixture.round_trip(|project, warnings| {
        assert!(warnings.is_empty(), "{warnings:?}");
        let format = project.script_format.as_ref().unwrap();
        use WritingDirection::{LeftToRight, Natural, RightToLeft};
        for (index, expected) in [RightToLeft, LeftToRight, Natural, Natural, Natural]
            .into_iter()
            .enumerate()
        {
            let paragraph = format.paragraph_format(Element::Custom(index as u32));
            assert_eq!(paragraph.writing_direction, expected);
            assert_eq!(paragraph.alignment, ParagraphAlignment::Left);
        }
        let item = project.get(fixture.script).unwrap();
        let witness = "LAT 12 אבג (45) END";
        assert_eq!(item.text, [witness; 3].join("\n"));
        let rich = item.rich_text.as_ref().unwrap();
        let document = item.script.as_ref().unwrap();
        for (row, direction) in [Natural, LeftToRight, RightToLeft].into_iter().enumerate() {
            let start = row * (witness.len() + 1);
            assert_eq!(
                rich.paragraph_style_at(start).unwrap().writing_direction,
                direction
            );
            assert_eq!(document.kind(row), Element::Custom(0));
            assert_eq!(
                rich.format_at(start + "LAT 12 ".len()).writing_direction,
                RightToLeft
            );
            assert_eq!(
                rich.format_at(start + "LAT 12 אבג".len()).writing_direction,
                Natural
            );
        }
        assert!(format.paragraph_format(Element::Custom(0)).tab_stops.is_empty());
        assert_eq!(
            format.paragraph_format(Element::Custom(1)).tab_stops,
            [ParagraphTabStop::left(720)],
        );
        let mut reordered = format.clone();
        assert!(reordered.move_element(0, 1));
        let matched = crate::scriptwriting::ScriptDocument::match_existing(
            &item.text,
            Some(rich),
            &reordered,
        );
        assert!((0..3).all(|row| matched.kind(row) == Element::Custom(0)));
    });
}

#[test]
fn ssfi_t12_complete_authored_tab_geometry_survives_import_and_reopen() {
    use crate::rich_text::TabAlignment;
    let fixture = Fixture::new();
    fs::write(
        &fixture.format,
        format!(
            "{HEADER}<Units>Points</Units><ScriptElements>
            <Element><Title>Cue</Title><ParagraphFormat><FirstTab>36</FirstTab><DefaultTabInterval>18</DefaultTabInterval><MinTabs>3</MinTabs></ParagraphFormat></Element>
            <Element><Title>Duplicate Cue</Title><ParagraphFormat><FirstTab>36</FirstTab><DefaultTabInterval>18</DefaultTabInterval><MinTabs>3</MinTabs></ParagraphFormat></Element>
            <Element><Title>Zero First</Title><ParagraphFormat><Indent>15</Indent><FirstTab>0</FirstTab><DefaultTabInterval>18</DefaultTabInterval><MinTabs>2</MinTabs></ParagraphFormat></Element>
            <Element><Title>Default Interval</Title><ParagraphFormat><Indent>25</Indent><MinTabs>2</MinTabs></ParagraphFormat></Element>
            <Element><Title>Zero Interval</Title><ParagraphFormat><Indent>30</Indent><FirstTab>18</FirstTab><DefaultTabInterval>0</DefaultTabInterval><MinTabs>2</MinTabs></ParagraphFormat></Element>
            <Element><Title>Zero Minimum</Title><ParagraphFormat><Indent>35</Indent><FirstTab>18</FirstTab><MinTabs>0</MinTabs></ParagraphFormat></Element>
            <Element><Title>Zero Minimum Without First</Title><ParagraphFormat><Indent>40</Indent><DefaultTabInterval>18</DefaultTabInterval><MinTabs>0</MinTabs></ParagraphFormat></Element>
            </ScriptElements></ScrivenerScriptFormat>"
        ),
    ).unwrap();
    fs::write(
        &fixture.files[1],
        br"{\rtf1\ansi\deff0{\fonttbl{\f0 Courier;}}
\pard\tx720\tx1080\tx1440 A\tab B\tab C\tab D\tab E\par
\pard\tx720\tx1080 A\tab B\tab C\tab D\tab E\par
\pard\tx720\tx1080\tx1460 A\tab B\tab C\tab D\tab E\par
\pard\tx720\tx1080\tqc\tx1440 A\tab B\tab C\tab D\tab E\par
\pard\tx720\tx1080\tqr\tx1440 A\tab B\tab C\tab D\tab E\par
\pard\tx720\tx1080\tqdec\tx1440 A\tab B\tab C\tab D\tab E}",
    ).unwrap();
    fixture.round_trip(|project, warnings| {
        assert!(warnings.is_empty(), "{warnings:?}");
        let format = project.script_format.as_ref().unwrap();
        for (id, positions, interval) in [
            (0, &[720, 1080, 1440][..], Some(360)),
            (1, &[720, 1080, 1440, 1800][..], Some(360)),
            (2, &[360, 720][..], Some(360)),
            (3, &[720, 1440][..], None),
            (4, &[360, 1080][..], None),
            (5, &[360][..], None),
            (6, &[][..], Some(360)),
        ] {
            let style = format.paragraph_format(Element::Custom(id));
            assert_eq!(style.repeated_tab_stop_twips, interval);
            assert_eq!(style.tab_stops, positions.iter().copied().map(ParagraphTabStop::left).collect::<Vec<_>>());
        }
        let item = project.get(fixture.script).unwrap();
        let script = item.script.as_ref().unwrap();
        let rich = item.rich_text.as_ref().unwrap();
        let text = "A\tB\tC\tD\tE";
        assert_eq!(item.text, [text; 6].join("\n"));
        for (row, count, final_position, alignment) in [
            (0, 3, 1440, TabAlignment::Left),
            (1, 2, 1080, TabAlignment::Left),
            (2, 3, 1460, TabAlignment::Left),
            (3, 3, 1440, TabAlignment::Center),
            (4, 3, 1440, TabAlignment::Right),
            (5, 3, 1440, TabAlignment::Decimal),
        ] {
            let start = row * (text.len() + 1);
            let style = rich.paragraph_style_at(start).unwrap();
            assert_eq!(style.tab_stops.len(), count);
            let stop = style.tab_stops.last().unwrap();
            assert_eq!((stop.position_twips, stop.alignment), (final_position, alignment));
            let expected = if row == 0 { Element::Custom(0) } else { Element::GeneralText };
            assert_eq!(script.kind(row), expected);
            assert_eq!(script.matched_kind(row, start, Some(rich), format), expected);
            if alignment == TabAlignment::Decimal {
                assert!(!stop.column_terminators.is_empty());
                let role = Element::Custom(10);
                let decimal = ScriptFormat::custom(
                    "Decimal witness".into(),
                    vec![CustomElement {
                        id: 10,
                        label: "Decimal".into(),
                        shortcut: None,
                        rules: ElementFormat::new(0, false, role, role),
                        paragraph: style.clone(),
                        details: CustomElementDetails::default(),
                    }],
                ).unwrap();
                assert_eq!(decimal.match_paragraph(style.clone()), role);
                let mut different = style;
                different.tab_stops.last_mut().unwrap().column_terminators.push('|');
                assert_eq!(decimal.match_paragraph(different), Element::GeneralText);
            }
        }
    });
}

#[test]
fn ssfi_t12_empty_tab_collisions_follow_imported_role_order() {
    let fixture = Fixture::new();
    for (interval, position) in [("", 720), ("<DefaultTabInterval>18</DefaultTabInterval>", 360)] {
        fs::write(
            &fixture.files[1],
            format!(r"{{\rtf1\ansi\pard Zero Stops\par\pard\tx{position} A\tab B}}"),
        ).unwrap();
        for labels in [["Cue", "Body"], ["Body", "Cue"]] {
            let roles = labels.map(|label| {
                format!(
                    "<Element><Title>{label}</Title><ParagraphFormat>{interval}<MinTabs>0</MinTabs></ParagraphFormat></Element>"
                )
            });
            fs::write(
                &fixture.format,
                format!("{HEADER}<Units>Points</Units><ScriptElements>{}{}</ScriptElements></ScrivenerScriptFormat>", roles[0], roles[1]),
            ).unwrap();
            fixture.round_trip(|project, warnings| {
                assert!(warnings.is_empty(), "{warnings:?}");
                let format = project.script_format.as_ref().unwrap();
                let [earlier, later] = [Element::Custom(0), Element::Custom(1)];
                assert_eq!([format.label(earlier), format.label(later)], labels);
                let first = format.paragraph_format(earlier);
                let second = format.paragraph_format(later);
                assert!(first.tab_stops.is_empty());
                assert_eq!(second.tab_stops, [ParagraphTabStop::left(position)]);
                assert_eq!(second.left_tab_stop_twips, Some(position));
                assert_eq!(format.match_paragraph(first), earlier);
                assert_eq!(format.match_paragraph(second), later);
                let item = project.get(fixture.script).unwrap();
                let script = item.script.as_ref().unwrap();
                assert_eq!(item.text, "Zero Stops\nA\tB");
                if interval.is_empty() {
                    assert_eq!(script.kind(0), earlier);
                }
                assert_eq!(script.kind(1), later);
            });
        }
    }
}

fn legacy_archive(object: &objc2::runtime::AnyObject) -> Vec<u8> {
    use objc2::{
        class, msg_send,
        rc::Retained,
        runtime::{AnyObject, Bool},
    };
    // The keyed archiver returns NSData with owned storage for these trusted test objects.
    unsafe {
        let data: Retained<AnyObject> = msg_send![class!(NSKeyedArchiver),
            archivedDataWithRootObject: object, requiringSecureCoding: Bool::YES,
            error: std::ptr::null_mut::<*mut AnyObject>()];
        let bytes: *const std::ffi::c_void = msg_send![&*data, bytes];
        let len: usize = msg_send![&*data, length];
        std::slice::from_raw_parts(bytes.cast::<u8>(), len).to_vec()
    }
}

#[test]
fn ssfi_t14_legacy_companions_match_current_across_units_routes_and_encodings() {
    use plist::{Dictionary, Value};

    const CURRENT: &str = r#"<ScrivenerScriptFormat><Name>Draft</Name><Units>Points</Units><ScriptElements>
<Element><Title>Cue</Title><KeyEquivalent>Q</KeyEquivalent>
<NextElement>Speech</NextElement><NextElementOnEmptyLineTab>Cue</NextElementOnEmptyLineTab>
<NextElementOnTabAfterTyping>Speech</NextElementOnTabAfterTyping>
<ParagraphFormat><Indent>18</Indent><FirstLineIndent>27</FirstLineIndent><TailIndent>-36</TailIndent>
<FirstTab>36</FirstTab><DefaultTabInterval>18</DefaultTabInterval><MinTabs>2</MinTabs>
<Alignment>Right</Alignment><WritingDirection>RightToLeft</WritingDirection>
<Spacing>1.25</Spacing><SpaceBefore>0.75</SpaceBefore></ParagraphFormat>
<AutoCompleteList><Completions><Completion>Second</Completion><Completion>First</Completion></Completions></AutoCompleteList>
</Element><Element><Title>Speech</Title><KeyEquivalent>S</KeyEquivalent>
<NextElement>Cue</NextElement><NextElementOnEmptyLineTab>Speech</NextElementOnEmptyLineTab>
<NextElementOnTabAfterTyping>Cue</NextElementOnTabAfterTyping>
<ParagraphFormat><Indent>36</Indent></ParagraphFormat>
<AutoCompleteList><Completions><Completion>Only speech</Completion></Completions></AutoCompleteList>
</Element></ScriptElements></ScrivenerScriptFormat>"#;

    let baseline = Fixture::new();
    fs::write(&baseline.format, CURRENT).unwrap();
    let current = import_scrivener_with_warnings(&baseline.root)
        .unwrap()
        .project
        .script_format
        .unwrap();
    baseline.round_trip(|project, warnings| {
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(project.script_format.as_ref(), Some(&current));
    });

    for (case, unit, factor) in [
        (0, Some(0), 72.0),
        (1, Some(1), 72.0 / 2.54),
        (2, Some(47), 1.0),
        (3, None, 72.0),
    ] {
        let mut roles = Vec::new();
        for (index, (name, shortcut, terms)) in [
            ("Cue", "Q", vec!["Second", "First"]),
            ("Speech", "S", vec!["Only speech"]),
        ]
        .into_iter()
        .enumerate()
        {
            let mut role = Dictionary::new();
            let mut set = |key: &str, value: Value| {
                role.insert(format!("KBScriptElement{key}Key"), value);
            };
            set("Title", name.into());
            set("KeyEquivalent", shortcut.into());
            set("NextElementOnReturn", ((1 - index) as i64).into());
            set("NextElementOnEmptyLineTab", (index as i64).into());
            set("NextElementOnTabAfterTyping", ((1 - index) as i64).into());
            set(
                "HeadIndentInInches",
                Value::Real((index as f64 + 1.0) * 18.0 / factor),
            );
            set(
                "AutoCompleteList",
                Value::Array(terms.into_iter().map(Value::from).collect()),
            );
            if index == 0 {
                set("FirstLineHeadIndentInInches", Value::Real(27.0 / factor));
                set("TailIndentInInches", Value::Real(-36.0 / factor));
                set("FirstTabInInches", Value::Real(36.0 / factor));
                set("DefaultTabIntervalInInches", Value::Real(18.0 / factor));
                set("MinimumTabNumber", 2_i64.into());
                set("Alignment", 2_i64.into());
                set("Spacing", Value::Real(1.25));
                set("SpacingBefore", Value::Real(0.75));
                set("WritingDirection", 1_i64.into());
            }
            roles.push(Value::Dictionary(role));
        }
        let mut settings = Dictionary::from_iter([
            ("SCRScriptSettingsFormatTitleKey".to_owned(), "Draft".into()),
            (
                "SCRScriptSettingsElementsKey".to_owned(),
                Value::Array(roles),
            ),
        ]);
        if let Some(unit) = unit {
            settings.insert(
                "SCRScriptSettingsParagraphStyleUnitsKey".into(),
                Value::from(i64::from(unit)),
            );
        }
        let mut bytes = Vec::new();
        let plist = Value::Dictionary(settings);
        if case % 2 == 0 {
            plist.to_writer_xml(&mut bytes).unwrap();
        } else {
            plist.to_writer_binary(&mut bytes).unwrap();
        }
        let fixture = Fixture::new();
        fs::write(&fixture.format, bytes).unwrap();
        fixture.round_trip(|project, warnings| {
            assert!(warnings.is_empty(), "{warnings:?}");
            let format = project.script_format.as_ref().unwrap();
            assert_eq!(format.name(), current.name());
            assert_eq!(format.ordered_elements(), current.ordered_elements());
            for &id in current.ordered_elements() {
                assert_eq!(format.label(id), current.label(id));
                assert_eq!(format.shortcut(id), current.shortcut(id));
                assert_eq!(format.paragraph_format(id), current.paragraph_format(id));
                let actual = format.element(id);
                let expected = current.element(id);
                assert_eq!(
                    (actual.enter, actual.tab, actual.tab_after_text),
                    (expected.enter, expected.tab, expected.tab_after_text)
                );
                assert_eq!(actual.completions.terms, expected.completions.terms);
                assert_eq!(actual.completions.action, CompletionAction::None);
                assert!(actual.completions.phrase.is_none());
            }
        });
    }
}

#[test]
fn ssfi_t14_legacy_openstep_controls_defaults_recovery_and_template_import() {
    let fixture = Fixture::new();
    fs::write(
        &fixture.format,
        br#"{
 SCRScriptSettingsElementsKey = (
   {
     KBScriptElementTitleKey = "First";
     KBScriptElementHeadIndentInInchesKey = "0.25";
     KBScriptElementFirstLineHeadIndentInInchesKey = "bad";
     KBScriptElementNextElementOnReturnKey = "1";
     KBScriptElementNextElementOnEmptyLineTabKey = "bad";
     KBScriptElementNextElementOnTabAfterTypingKey = "0";
     KBScriptElementAllowTabsKey = "No";
     KBScriptElementEmptyLineTabShouldInsertStringKey = "YES";
     KBScriptElementStringToInsertOnEmptyLineTabKey = " (cue) ";
     KBScriptElementStringToInsertOnTabAfterTypingKey = "(x)";
     KBScriptElementAutoCompleteListKey = ("Second", "First");
     KBScriptElementAlignmentKey = "1";
     KBScriptElementWritingDirectionKey = "0";
     KBScriptElementSpacingKey = "1.25";
     KBScriptElementSpacingBeforeKey = "0.75";
     KBScriptElementMinimumLineHeightKey = "12";
     KBScriptElementMaximumLineHeightKey = "20";
     KBScriptElementUnderlineStyleKey = "Single";
     KBScriptElementAllCapsKey = "1";
     KBScriptElementStyleDelimiterKey = "(:)";
     KBScriptElementItalicsAfterDelimiterKey = "true";
   },
   { KBScriptElementTitleKey = "Second"; KBScriptElementUnderlineStyleKey = "9"; },
 );
}"#,
    )
    .unwrap();
    let template = import_script_format_template(&fixture.format).unwrap();
    fixture.round_trip(|project, warnings| {
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(project.script_format.as_ref(), Some(&template));
        let first = template.custom_element(Element::Custom(0)).unwrap();
        let second = template.custom_element(Element::Custom(1)).unwrap();
        assert_eq!(template.name(), "Screenplay");
        assert_eq!(first.paragraph.left_inset_twips, 360);
        assert_eq!(first.paragraph.first_line_offset_twips, 0);
        assert_eq!(first.paragraph.alignment, ParagraphAlignment::Center);
        assert_eq!(
            first.paragraph.writing_direction,
            WritingDirection::LeftToRight
        );
        assert_eq!(first.paragraph.line_spacing_twips, 60);
        assert_eq!(first.paragraph.space_before_twips, 180);
        assert_eq!(first.paragraph.minimum_line_height_twips, Some(240));
        assert_eq!(first.paragraph.maximum_line_height_twips, Some(400));
        assert_eq!(first.rules.enter, Element::Custom(1));
        assert_eq!(first.rules.tab, Element::GeneralText);
        assert_eq!(first.rules.tab_after_text, Some(Element::Custom(0)));
        assert_eq!(second.rules.enter, Element::GeneralText);
        assert!(!first.rules.allow_tabs);
        assert_eq!(first.rules.empty_tab_action(), EmptyTabAction::Insert);
        assert_eq!(first.rules.empty_tab_insert, " (cue) ");
        assert_eq!(first.rules.populated_tab_insert, "(x)");
        assert_eq!(first.rules.completions.terms, ["Second", "First"]);
        assert_eq!(first.rules.completions.action, CompletionAction::None);
        assert!(second.rules.completions.terms.is_empty());
        assert!(first.details.underline && second.details.underline);
        assert!(template.all_caps(Element::Custom(0)));
        assert_eq!(first.details.style_delimiter, "(:)");
        assert!(first.details.italics_after_delimiter);
    });

    for (source, empty) in [
        (r#"{ SCRScriptSettingsFormatTitleKey = "Named"; }"#, false),
        (
            r#"{ SCRScriptSettingsFormatTitleKey = "Named"; SCRScriptSettingsElementsKey = (); }"#,
            true,
        ),
    ] {
        let fixture = Fixture::new();
        fs::write(&fixture.format, source).unwrap();
        let template = import_script_format_template(&fixture.format).unwrap();
        fixture.round_trip(|project, warnings| {
            assert!(warnings.is_empty(), "{warnings:?}");
            assert_eq!(project.script_format.as_ref(), Some(&template));
            assert_eq!(template.name(), "Named");
            if empty {
                assert!(template.ordered_elements().is_empty());
            } else {
                assert_eq!(
                    template.ordered_elements(),
                    ScriptFormat::default().ordered_elements()
                );
            }
        });
    }

    for invalid in [
        "invalid script template",
        "{ SCRScriptSettingsElementsKey = failed; }",
        "{ SCRScriptSettingsElementsKey = ( { bogus = value; } ); }",
        "{ SomethingUnrelated = value; }",
    ] {
        let fixture = Fixture::new();
        fs::write(&fixture.format, invalid).unwrap();
        assert_eq!(
            import_script_format_template(&fixture.format)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData
        );
        fixture.round_trip(|project, warnings| {
            assert!(project.script_format.is_none());
            assert!(
                warnings
                    .iter()
                    .any(|warning| warning.contains("Using Screenplay"))
            );
        });
    }
}

#[test]
fn ssfi_t14_legacy_archived_attributes_preserve_only_typed_values() {
    use objc2::{
        class, msg_send,
        rc::{Retained, autoreleasepool},
        runtime::AnyObject,
    };
    use objc2_foundation::NSString;
    use plist::{Dictionary, Value};

    let (regular, bold, italic, color, wrong_class) = autoreleasepool(|_| unsafe {
        let font = |name: &str| {
            let name = NSString::from_str(name);
            let font: Retained<AnyObject> =
                msg_send![class!(NSFont), fontWithName: &*name, size: 15.5_f64];
            legacy_archive(&font)
        };
        let color: Retained<AnyObject> = msg_send![class!(NSColor),
            colorWithCalibratedRed: 0.25_f64, green: 0.5_f64, blue: 0.75_f64, alpha: 0.5_f64];
        (
            font("Courier"),
            font("Courier-Bold"),
            font("Courier-Oblique"),
            legacy_archive(&color),
            legacy_archive(NSString::from_str("wrong archive class").as_ref()),
        )
    });
    let openstep_font = regular.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let openstep = Fixture::new();
    fs::write(&openstep.format, format!(
        "{{ SCRScriptSettingsElementsKey = ({{ KBScriptElementTitleKey = Styled;          KBScriptElementFontKey = <{openstep_font}>; }}); }}"
    )).unwrap();
    openstep.round_trip(|project, warnings| {
        assert!(warnings.is_empty(), "{warnings:?}");
        let format = project.script_format.as_ref().unwrap();
        let details = &format.custom_element(Element::Custom(0)).unwrap().details;
        assert_eq!(details.font_size_half_points, Some(31));
    });
    let plist = Value::Dictionary(Dictionary::from_iter([(
        "SCRScriptSettingsElementsKey".to_owned(),
        Value::Array(vec![
            Value::Dictionary(Dictionary::from_iter([
                ("KBScriptElementTitleKey".to_owned(), "Styled".into()),
                ("KBScriptElementFontKey".to_owned(), Value::Data(regular)),
                ("KBScriptElementBoldFontKey".to_owned(), Value::Data(bold)),
                (
                    "KBScriptElementItalicFontKey".to_owned(),
                    Value::Data(italic),
                ),
                ("KBScriptElementTextColorKey".to_owned(), Value::Data(color)),
            ])),
            Value::Dictionary(Dictionary::from_iter([
                ("KBScriptElementTitleKey".to_owned(), "Fallback".into()),
                (
                    "KBScriptElementFontKey".to_owned(),
                    Value::Data(wrong_class),
                ),
                (
                    "KBScriptElementTextColorKey".to_owned(),
                    Value::Data(vec![1, 2, 3]),
                ),
            ])),
        ]),
    )]));
    let mut bytes = Vec::new();
    plist.to_writer_binary(&mut bytes).unwrap();
    let fixture = Fixture::new();
    fs::write(&fixture.format, bytes).unwrap();
    fixture.round_trip(|project, warnings| {
        assert!(warnings.is_empty(), "{warnings:?}");
        let format = project.script_format.as_ref().unwrap();
        let details = &format.custom_element(Element::Custom(0)).unwrap().details;
        let expected = platform_named_font("Courier", 31).unwrap();
        assert_eq!(
            details.font_family.as_deref(),
            Some(expected.family.as_str())
        );
        assert_eq!(details.font_size_half_points, Some(31));
        assert_eq!(details.bold_font, platform_named_font("Courier-Bold", 31));
        assert_eq!(
            details.italic_font,
            platform_named_font("Courier-Oblique", 31)
        );
        assert_eq!(
            details.foreground,
            Some(TextColor {
                red: 64,
                green: 128,
                blue: 191,
                alpha: 128
            })
        );
        let fallback = &format.custom_element(Element::Custom(1)).unwrap().details;
        let fonts = ScriptFonts::platform();
        assert_eq!(
            fallback.font_family.as_deref(),
            Some(fonts.script.family.as_str())
        );
        assert_eq!(
            fallback.font_size_half_points,
            Some(fonts.script.half_points)
        );
        assert_eq!(fallback.foreground, None);
    });
}

#[cfg(target_os = "macos")]
#[test]
fn skn_t06_both_formats_and_both_authored_keep_encodings_reopen() {
    use crate::rich_text::ParagraphKeep::{Atomic, Off, Splittable};

    let fixture = Fixture::new();
    let current = format!(
        "{HEADER}<ScriptElements>{}</ScriptElements></ScrivenerScriptFormat>",
        ROLES.replacen(
            "<ParagraphFormat>",
            "<ParagraphFormat><KeepWithNext>Yes</KeepWithNext>",
            1
        )
    );
    let legacy = r#"<?xml version="1.0"?><plist version="1.0"><dict>
        <key>SCRScriptSettingsFormatTitleKey</key><string>Legacy Keep</string>
        <key>SCRScriptSettingsElementsKey</key><array><dict>
        <key>KBScriptElementTitleKey</key><string>Cue</string>
        <key>KBScriptElementKeepWithNextKey</key><true/>
        </dict></array></dict></plist>"#;
    for format in [current.as_str(), legacy] {
        fs::write(&fixture.format, format).unwrap();
        for body in [
            br"{\rtf1\ansi Atomic<$ScrKeepWithNext>\par Splittable<$ScrKeepWithNextSplittable>\par Plain}".as_slice(),
            br"{\rtf1\ansi\pard\keepn\keep Atomic\par\pard\keepn Splittable\par\pard Plain}".as_slice(),
        ] {
            fs::write(&fixture.files[1], body).unwrap();
            fixture.round_trip(|project, warnings| {
                let item = project.get(fixture.script).unwrap();
                assert_eq!(item.text, "Atomic\nSplittable\nPlain");
                let rich = item.rich_text.as_ref().unwrap();
                let modes: Vec<_> = [0, "Atomic\n".len(), "Atomic\nSplittable\n".len()]
                    .map(|start| rich.paragraph_style_at(start).map_or(Off, |style| style.keep_with_next))
                    .to_vec();
                assert_eq!(modes, [Atomic, Splittable, Off], "{body:?}");
                let format = project.script_format.as_ref().unwrap_or_else(|| panic!("{warnings:?}"));
                assert!(format.custom_element(Element::Custom(0)).unwrap().details.keep_with_next);
                assert_eq!(format.paragraph_format(Element::Custom(0)).keep_with_next, Atomic);
                assert_eq!(format.match_paragraph(format.paragraph_format(Element::Custom(0))), Element::Custom(0));
            });
        }
    }
}
