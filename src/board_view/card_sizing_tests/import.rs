use super::*;
use plist::{Dictionary, Value};
use std::{fs, path::PathBuf};

const DRAFT: Uuid = Uuid::from_u128(1);
const RESEARCH: Uuid = Uuid::from_u128(2);
const TRASH: Uuid = Uuid::from_u128(3);
const MAIN_WIDTH: &str = "mainDocumentEditor.cardWidth";
const SUPPORTING_WIDTH: &str = "supportingDocumentEditor.cardWidth";
const MAIN_RATIO: &str = "mainDocumentEditor.cardRatio";
const SUPPORTING_RATIO: &str = "supportingDocumentEditor.cardRatio";

struct Source {
    directory: PathBuf,
    package: PathBuf,
}

impl Source {
    fn new(plist: Option<Vec<u8>>, xml: Option<&str>) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("scribbler-csi-{}", Uuid::new_v4()));
        let package = directory.join("Sizing.scriv");
        fs::create_dir_all(package.join("Files/Data")).unwrap();
        fs::create_dir_all(package.join("Settings")).unwrap();
        let board = |id, kind, card_ids: [u128; 2]| {
            let [origin, offset] = card_ids.map(Uuid::from_u128);
            format!(
                r#"<BinderItem UUID="{id}" Type="{kind}">
                <CorkboardAndOutliner><CorkboardSettings><Arrangement>Freeform</Arrangement>
                    <FreeformCorkboardDocuments>
                        <IndexCardBinderUUID Position="0,0">{origin}</IndexCardBinderUUID>
                        <IndexCardBinderUUID Position="0.75,0.125">{offset}</IndexCardBinderUUID>
                    </FreeformCorkboardDocuments>
                </CorkboardSettings></CorkboardAndOutliner>
                <Children>
                    <BinderItem UUID="{origin}" Type="Text"><Title>Origin</Title></BinderItem>
                    <BinderItem UUID="{offset}" Type="Text"><Title>Offset</Title></BinderItem>
                </Children></BinderItem>"#
            )
        };
        let draft = board(DRAFT, "DraftFolder", [4, 5]);
        let research = board(RESEARCH, "ResearchFolder", [6, 7]);
        fs::write(
            package.join("Sizing.scrivx"),
            format!(
                r#"<ScrivenerProject Version="2.0"><Binder>
                  {draft}{research}<BinderItem UUID="{TRASH}" Type="TrashFolder"/>
                </Binder></ScrivenerProject>"#
            ),
        )
        .unwrap();
        if let Some(plist) = plist {
            fs::write(package.join("Settings/ui.plist"), plist).unwrap();
        }
        if let Some(xml) = xml {
            fs::write(package.join("Settings/ui-common.xml"), xml).unwrap();
        }
        Self { directory, package }
    }

    fn snapshot(&self) -> [Option<Vec<u8>>; 3] {
        [
            "Sizing.scrivx",
            "Settings/ui.plist",
            "Settings/ui-common.xml",
        ]
        .map(|path| match fs::read(self.package.join(path)) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => panic!("{path}: {error}"),
        })
    }

    fn routes(&self) -> [PathBuf; 2] {
        [self.package.clone(), self.package.join("Sizing.scrivx")]
    }

    fn open(&self, path: &std::path::Path) -> Project {
        let imported = scribbler::interchange::open_scrivener_with_warnings(path).unwrap();
        imported.project
    }

    fn reopen(&self, project: &Project) -> Project {
        let saved = self.directory.join("Converted.scbr");
        project.write(&saved).unwrap();
        Project::read(saved).unwrap()
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn xml(primary: &str, editor1: &str, editor2: &str) -> String {
    format!(
        r#"<UIStates><Editors Primary="{primary}" Active="{primary}">
            <Editor1><Corkboard>{editor1}</Corkboard></Editor1>
            <Editor2><Corkboard>{editor2}</Corkboard></Editor2>
        </Editors></UIStates>"#
    )
}

fn ratio(value: &str) -> String {
    format!("<CardHeightRatio>{value}</CardHeightRatio>")
}

fn plist<const N: usize>(pairs: [(&str, Value); N]) -> Vec<u8> {
    let dictionary: Dictionary = pairs
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect();
    let mut data = Vec::new();
    Value::Dictionary(dictionary)
        .to_writer_xml(&mut data)
        .unwrap();
    data
}

fn modern(primary: &str, main_width: f64) -> Source {
    Source::new(
        Some(plist([
            (MAIN_WIDTH, Value::Real(main_width)),
            (SUPPORTING_WIDTH, Value::Real(420.5)),
        ])),
        Some(&xml(
            primary,
            &ratio("0.60000"),
            &ratio("1.399999976158142"),
        )),
    )
}

fn assert_sizing(project: &Project, expected: [(u32, CardRatio); 2]) {
    for (secondary, (width, ratio)) in [false, true].into_iter().zip(expected) {
        assert_eq!(
            project.group_views.card_sizing(secondary),
            CardSizing {
                width,
                ratio,
                ..CardSizing::default()
            }
        );
    }
}

fn board_fixture(project: Project) -> Fixture {
    Fixture {
        project,
        group: DRAFT,
        second_group: RESEARCH,
        ..Fixture::new()
    }
}

fn board_geometry(fixture: &mut Fixture) -> (egui::Vec2, egui::Vec2) {
    let output = fixture.frame(Vec::new());
    let origin = card_rect(&output, "Origin");
    let offset = card_rect(&output, "Offset");
    assert_eq!(origin.size(), offset.size());
    (origin.size(), offset.min - origin.min)
}

fn assert_modern_geometry(fixture: &mut Fixture) {
    assert_sizing(
        &fixture.project,
        [(150, CardRatio::FiveByThree), (421, CardRatio::FiveBySeven)],
    );
    for secondary in [false, true] {
        fixture.secondary = secondary;
        for group in [fixture.group, fixture.second_group] {
            let current = fixture.group;
            fixture.group = group;
            let (size, offset) = board_geometry(fixture);
            fixture.group = current;
            let (expected_width, expected_height, x, y) = if secondary {
                (421.0, 589.0, 316.0, 53.0)
            } else {
                (150.0, 90.0, 113.0, 19.0)
            };
            assert_eq!(size, egui::vec2(expected_width, expected_height));
            assert_eq!(offset, egui::vec2(x, y));
        }
    }
}

#[test]
fn e_csi_01_modern_routes_split_geometry_navigation_and_reopen() {
    let source = modern("Editor1", 150.0);
    let before = source.snapshot();
    for path in source.routes() {
        let mut fixture = board_fixture(source.open(&path));
        assert_modern_geometry(&mut fixture);
        assert_eq!(source.snapshot(), before);
        fixture = board_fixture(source.reopen(&fixture.project));
        assert_modern_geometry(&mut fixture);
        assert_eq!(source.snapshot(), before);
    }
}

#[test]
fn e_csi_02_identity_fractional_width_and_ratio_change_are_split_local() {
    let source = modern("Editor2", 150.0);
    let before = source.snapshot();
    let mut fixture = board_fixture(source.open(&source.package));
    assert_modern_geometry(&mut fixture);
    fixture.secondary = false;
    fixture.click("Origin");
    let main_before = board_geometry(&mut fixture);
    fixture.secondary = true;
    fixture.click("Origin");
    let (support_size, support_offset) = board_geometry(&mut fixture);
    fixture.set_ratio_with_slider(CardRatio::FiveByTwo);
    assert_eq!(
        board_geometry(&mut fixture),
        (egui::vec2(support_size.x, 168.0), support_offset)
    );
    fixture.secondary = false;
    assert_eq!(board_geometry(&mut fixture), main_before);
    assert_sizing(
        &fixture.project,
        [(150, CardRatio::FiveByThree), (421, CardRatio::FiveByTwo)],
    );
    source.reopen(&fixture.project);
    assert_eq!(source.snapshot(), before);

    let source = modern("Editor1", 214.89898681640625);
    let before = source.snapshot();
    let project = source.open(&source.package);
    assert_sizing(
        &source.reopen(&project),
        [(215, CardRatio::FiveByThree), (421, CardRatio::FiveBySeven)],
    );
    assert_eq!(source.snapshot(), before);
}

#[test]
fn e_csi_03_partial_and_malformed_settings_recover_independently() {
    use CardRatio::*;
    let defaults = (300, SixByFour);
    let modern_xml = xml("Editor1", &ratio("0.8"), &ratio("1.2"));
    let incomplete_xml = xml("Editor1", &ratio("0.4"), "");
    let unsupported_xml = xml("Editor1", &ratio("0.7"), &ratio("1.8"));
    for (plist, xml, expected) in [
        (None, None, [defaults; 2]),
        (
            Some(plist([
                (MAIN_WIDTH, Value::String("150".into())),
                (SUPPORTING_WIDTH, Value::Integer(100.into())),
            ])),
            Some(modern_xml.as_str()),
            [(300, FiveByFour), (100, FiveBySix)],
        ),
        (
            Some(plist([
                (MAIN_WIDTH, Value::Real(99.9)),
                (SUPPORTING_WIDTH, Value::Real(750.1)),
            ])),
            Some(modern_xml.as_str()),
            [(300, FiveByFour), (300, FiveBySix)],
        ),
        (
            Some(b"<?xml version='1.0'?><plist><dict><key>broken".to_vec()),
            Some(modern_xml.as_str()),
            [(300, FiveByFour), (300, FiveBySix)],
        ),
        (
            Some(plist([
                (SUPPORTING_WIDTH, Value::Integer(750.into())),
                (SUPPORTING_RATIO, Value::Integer(9.into())),
                ("indexCardHeightRatio", Value::Integer(8.into())),
            ])),
            Some(incomplete_xml.as_str()),
            [(300, FiveByTwo), (750, SixByFour)],
        ),
        (
            Some(plist([(MAIN_WIDTH, Value::Real(f64::INFINITY))])),
            Some(unsupported_xml.as_str()),
            [defaults, (300, FiveByNine)],
        ),
    ] {
        let source = Source::new(plist, xml);
        let before = source.snapshot();
        for path in source.routes() {
            let project = source.open(&path);
            assert_sizing(&project, expected);
            assert_sizing(&source.reopen(&project), expected);
            assert_eq!(source.snapshot(), before);
        }
    }

    #[cfg(unix)]
    {
        let source = Source::new(None, Some(&modern_xml));
        let outside = source.directory.join("outside.plist");
        fs::write(&outside, plist([(MAIN_WIDTH, Value::Real(222.0))])).unwrap();
        std::os::unix::fs::symlink(&outside, source.package.join("Settings/ui.plist")).unwrap();
        let before = source.snapshot();
        let project = source.open(&source.package);
        let expected = [(300, FiveByFour), (300, FiveBySix)];
        assert_sizing(&project, expected);
        assert_sizing(&source.reopen(&project), expected);
        assert_eq!(source.snapshot(), before);
    }
}

#[test]
fn e_csi_04_legacy_precedence_recovery_routes_and_reopen() {
    use CardRatio::*;
    let per_editor = [
        (MAIN_WIDTH, Value::Integer(180.into())),
        (SUPPORTING_WIDTH, Value::Real(515.5)),
        (MAIN_RATIO, Value::Integer(7.into())),
        (SUPPORTING_RATIO, Value::Real(3.333)),
        ("interCardSpacing", Value::Integer(99.into())),
    ];
    for xml in [None, Some("<UIStates><Editors>")] {
        let shared: Dictionary = per_editor
            .clone()
            .into_iter()
            .chain([
                ("defaultCardSpacing", Value::Integer(240.into())),
                ("indexCardHeightRatio", Value::Integer(3.into())),
            ])
            .map(|(key, value)| (key.to_owned(), value))
            .collect();
        let mut binary = Vec::new();
        Value::Dictionary(shared)
            .to_writer_binary(&mut binary)
            .unwrap();
        for (bytes, expected) in [
            (binary, [(240, FiveByThree); 2]),
            (
                plist(per_editor.clone()),
                [(180, FiveBySeven), (516, SixByFour)],
            ),
            (
                plist([
                    (MAIN_WIDTH, Value::Integer(180.into())),
                    (SUPPORTING_RATIO, Value::Real(3.333)),
                    ("defaultCardSpacing", Value::Integer(751.into())),
                    ("indexCardHeightRatio", Value::Real(4.1)),
                ]),
                [(180, SixByFour), (300, SixByFour)],
            ),
        ] {
            let source = Source::new(Some(bytes), xml);
            let before = source.snapshot();
            for path in source.routes() {
                let project = source.open(&path);
                assert_sizing(&project, expected);
                assert_sizing(&source.reopen(&project), expected);
                assert_eq!(source.snapshot(), before);
            }
        }
    }
}
