use super::*;
use scribbler::{
    rich_text::{FormatChange, RichText},
    scriptwriting::{Element, ScriptDocument},
};
use std::path::Path;

struct Fixture {
    workspace: Workspace,
    directory: PathBuf,
    id: Uuid,
}

impl Fixture {
    fn new(source: &str) -> Self {
        let mut workspace = Workspace::blank();
        workspace
            .compile_settings
            .switch_output(CompileFormat::Fountain);
        workspace.compile_settings.fountain.metadata.clear();
        let item = &mut workspace.project.items[0].children[0];
        let (script, text) = ScriptDocument::from_fountain(source);
        item.script = Some(script);
        item.text = text;
        let directory = std::env::temp_dir().join(format!("scribbler-preserve-{}", Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        Self {
            id: item.id,
            workspace,
            directory,
        }
    }

    fn item(&self) -> &Item {
        self.workspace.project.get(self.id).unwrap()
    }

    fn item_mut(&mut self) -> &mut Item {
        self.workspace.project.get_mut(self.id).unwrap()
    }

    fn reopen(&mut self) {
        let path = self.directory.join("Screenplay.scribbler");
        self.workspace.project.write(&path).unwrap();
        self.workspace.project = Project::read(&path).unwrap();
    }

    fn compile(&mut self) -> String {
        let path = self.directory.join("Screenplay.fountain");
        self.workspace.compile_to(&[self.id], &path).unwrap();
        std::fs::read_to_string(path).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn ranges(item: &Item) -> &[std::ops::Range<usize>] {
    item.rich_text
        .as_ref()
        .map_or(&[], RichText::preserved_ranges)
}

fn mark(item: &mut Item, range: std::ops::Range<usize>) {
    assert!(
        item.rich_text
            .get_or_insert_with(Default::default)
            .toggle_preserved_formatting(&item.text, &[range])
    );
}

#[test]
fn spf_t01_selection_toggle_undo_redo_and_plain_text() {
    use rich_view::{PreservationCommand, TextHistory, TextSnapshot};
    let mut fixture = Fixture::new("@ADA\nSome dialogue.");
    let item = fixture.item_mut();
    let rich = item.rich_text.get_or_insert_with(Default::default);
    rich.apply(&item.text, 6..13, FormatChange::Italic(true));
    let original_text = item.text.clone();
    let original_spans = rich.spans().to_vec();
    let ctx = egui::Context::default();
    let body = Id::new(("body", item.id, false));
    let mut history = TextHistory::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        let before = TextSnapshot::capture(ui.ctx(), body, item);
        assert!(PreservationCommand::Toggle(6..10).apply(ui, body, item));
        history.record(ui, body, item, before);
        assert_eq!(ranges(item), std::slice::from_ref(&(6..10)));
        assert!(history.replay(ui, body, item, false));
        assert!(ranges(item).is_empty());
        assert!(history.replay(ui, body, item, true));
        assert_eq!(ranges(item), std::slice::from_ref(&(6..10)));
        assert!(PreservationCommand::Toggle(6..10).apply(ui, body, item));
        assert!(ranges(item).is_empty());
        mark(item, 6..10);
        mark(item, 8..13);
        assert_eq!(ranges(item), std::slice::from_ref(&(6..8)));
        mark(item, 5..7);
        assert_eq!(ranges(item), std::slice::from_ref(&(5..8)));
        let rich = item.rich_text.as_mut().unwrap();
        assert!(rich.toggle_preserved_formatting(&item.text, &[3..3, 9..11, 12..14]));
        assert_eq!(rich.preserved_ranges(), &[5..8, 9..11, 12..14]);
        assert_eq!(rich.spans(), original_spans);
        assert_eq!(item.text, original_text);

        let mut plain = Item::new("Plain context", Kind::Folder);
        plain.text = "Plain text".into();
        assert!(!PreservationCommand::Toggle(0..5).apply(ui, body, &mut plain));
        assert_eq!(plain.text, "Plain text");
        assert!(plain.rich_text.is_none());
        ui.add_enabled_ui(false, |ui| {
            assert!(!PreservationCommand::Toggle(9..11).apply(ui, body, item));
        });
        assert_eq!(ranges(item), &[5..8, 9..11, 12..14]);
    });
}

fn set_caret(ui: &egui::Ui, body: Id, cursor: usize) {
    let mut state = TextEdit::load_state(ui.ctx(), body).unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(
            egui::text::CCursor::new(cursor),
        )));
    state.store(ui.ctx(), body);
    ui.memory_mut(|memory| memory.request_focus(body));
}

#[test]
fn spf_t02_caret_typing_boundary_outline_conversion_and_reopen() {
    use rich_view::PreservationCommand;
    for source in ["!First last", "@ADA\nFirst last"] {
        let mut fixture = Fixture::new(source);
        if source.starts_with('!') {
            fixture.item_mut().script = None;
        }
        let ctx = egui::Context::default();
        let body = Id::new(("body", fixture.id, false));
        let end = fixture.item().text.len();
        let text = fixture.item().text.clone();
        mark(fixture.item_mut(), end - 10..end - 5);
        let _ = ctx.run_ui(Default::default(), |ui| {
            fixture.workspace.edit_text_item(ui, fixture.id, false);
            set_caret(ui, body, end);
            assert!(!PreservationCommand::Toggle(end..end).apply(ui, body, fixture.item_mut()));
            assert_eq!(fixture.item().text, text);
            assert_eq!(
                ranges(fixture.item()),
                std::slice::from_ref(&(end - 10..end - 5))
            );
        });
        let type_text = |ctx: &egui::Context, fixture: &mut Fixture, text: &str| {
            let input = egui::RawInput {
                events: vec![egui::Event::Text(text.into())],
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                fixture.workspace.edit_text_item(ui, fixture.id, false)
            });
        };
        type_text(&ctx, &mut fixture, " One");
        type_text(&ctx, &mut fixture, "Word");
        assert_eq!(ranges(fixture.item()), &[end - 10..end - 5, end..end + 8]);
        let _ = ctx.run_ui(Default::default(), |ui| {
            fixture.workspace.edit_text_item(ui, fixture.id, false);
            set_caret(ui, body, end + 8);
            assert!(!PreservationCommand::Toggle(end + 8..end + 8).apply(
                ui,
                body,
                fixture.item_mut()
            ));
        });
        type_text(&ctx, &mut fixture, " Two");
        assert_eq!(fixture.item().text, format!("{text} OneWord Two"));
        assert_eq!(ranges(fixture.item()), &[end - 10..end - 5, end..end + 8]);
        let mut outlines = Vec::new();
        for hidden in [false, true] {
            fixture.workspace.rich_editor.hide_markup = hidden;
            let output = ctx.run_ui(Default::default(), |ui| {
                fixture.workspace.edit_text_item(ui, fixture.id, false)
            });
            let gray_outline = ctx.global_style().visuals.weak_text_color();
            outlines.push(output.shapes.iter().filter(|shape| {
                matches!(&shape.shape, egui::Shape::Rect(rect) if rect.stroke.color == gray_outline && rect.stroke.width == 1.0)
            }).count());
        }
        assert!(outlines[0] > outlines[1], "{outlines:?}");

        let item = fixture.item_mut();
        let rich = item.rich_text.as_mut().unwrap();
        rich.apply(&item.text, end - 10..end + 12, FormatChange::Bold(true));
        assert!(rich.convert_to_default_formatting(&item.text));
        assert!(rich.format_at(end - 10).bold);
        assert!(!rich.format_at(end - 4).bold);
        assert!(rich.format_at(end).bold);
        assert!(!rich.format_at(end + 8).bold);
        let original = fixture.item().clone();
        fixture.reopen();
        assert_eq!(fixture.item().rich_text, original.rich_text);
        assert_eq!(fixture.item().text, original.text);
    }
    // Reconcile edit boundaries without a caret override, for typing and Return.
    for inserted in ["Z", "\n"] {
        for (at, expected) in [(1, 2..5), (2, 1..5), (4, 1..4)] {
            let mut rich = RichText::default();
            rich.set_preserved_formatting("abcde", 1..4, true);
            assert!(rich.reconcile_edit("abcde", at..at, inserted));
            assert_eq!(rich.preserved_ranges(), &[expected]);
        }
    }
    for (at, expected) in [(1, 1..3), (2, 1..3), (4, 1..4)] {
        let mut rich = RichText::default();
        rich.set_preserved_formatting("abcde", 1..4, true);
        assert!(rich.reconcile_edit("abcde", at..at + 1, ""));
        assert_eq!(rich.preserved_ranges(), &[expected]);
    }
}

fn check_reader(source: &str, expectation: &str) {
    let Some(reader) = std::env::var_os("SCRIBBLER_TEST_FOUNTAIN_READER") else {
        return;
    };
    let javascript = r#"
        const assert = require('node:assert/strict');
        const [reader, source, expectation] = process.argv.slice(1);
        const { Fountain } = require(reader);
        const { version } = require(reader + '/package.json');
        const output = new Fountain().parse(source, true);
        console.log('fountain-js ' + version + ': ' + output.html.script);
        const sides = output.tokens.filter(t => t.dual).map(t => t.dual);
        assert.equal(sides.join(','), expectation);
    "#;
    assert!(
        std::process::Command::new("node")
            .args(["-e", javascript])
            .arg(reader)
            .arg(source)
            .arg(expectation)
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn spf_t03_group_and_ungroup_two_dialogue_blocks() {
    let mut fixture = Fixture::new("@ADA\n(softly)\nFirst.\n@BEA\nSecond.");
    let end = fixture.item().text.len();
    mark(fixture.item_mut(), 0..end);
    let original = fixture.item().clone();
    let grouped = fixture.compile();
    assert_eq!(grouped, "@ADA\n(softly)\nFirst.\n\n@BEA ^\nSecond.\n");
    assert_eq!(fixture.item().rich_text, original.rich_text);
    assert_eq!(fixture.item().script, original.script);
    assert_eq!(fixture.item().text, original.text);
    check_reader(&grouped, "left,right");
    mark(fixture.item_mut(), 0..end);
    let ungrouped = fixture.compile();
    assert_eq!(ungrouped, grouped.replace(" ^", ""));
    check_reader(&ungrouped, "");
}

fn assert_markers(fixture: &mut Fixture, expected: &[&str]) -> String {
    fixture.reopen();
    let original = fixture.item().clone();
    let output = fixture.compile();
    assert_eq!(
        output
            .lines()
            .filter(|line| line.ends_with(" ^"))
            .collect::<Vec<_>>(),
        expected
    );
    assert_eq!(fixture.item().text, original.text);
    assert_eq!(fixture.item().script, original.script);
    assert_eq!(fixture.item().rich_text, original.rich_text);
    output
}

#[test]
fn spf_t04_export_eligibility_after_reopen() {
    let pair = "@ADA\nFirst.\n@BEA\nSecond.";
    let triple = "@ADA\nFirst.\n@BEA\nSecond.\n@CAL\nThird.";
    for (source, start, expected) in [
        ("@ADA\nFirst.", 0, &[][..]),
        (pair, 1, &[][..]),
        ("@ADA\nFirst.\n!An action.\n@BEA\nSecond.", 0, &[][..]),
        (triple, 0, &["@BEA ^", "@CAL ^"][..]),
    ] {
        let mut fixture = Fixture::new(source);
        let end = fixture.item().text.len();
        mark(fixture.item_mut(), start..end);
        let output = assert_markers(&mut fixture, expected);
        if source == triple {
            check_reader(&output, "left,right,right");
        }
    }
    let mut partial = Fixture::new(pair);
    let end = partial.item().text.len() - 3;
    mark(partial.item_mut(), 0..end);
    check_reader(&assert_markers(&mut partial, &["@BEA ^"]), "left,right");
    let mut adjacent = Fixture::new(pair);
    let split = adjacent.item().text.find("BEA").unwrap();
    let end = adjacent.item().text.len();
    mark(adjacent.item_mut(), 0..split);
    mark(adjacent.item_mut(), split..end);
    assert_markers(&mut adjacent, &[]);
    assert_eq!(ranges(adjacent.item()), &[0..split, split..end]);

    let mut unresolved = Fixture::new(pair);
    let end = unresolved.item().text.len();
    mark(unresolved.item_mut(), 0..end);
    unresolved
        .workspace
        .compile_settings
        .replacements
        .push(scribbler::compile::Replacement {
            find: "First.".into(),
            replace: "First.\nUnresolved".into(),
            ..Default::default()
        });
    let output = assert_markers(&mut unresolved, &["@BEA ^"]);
    assert!(output.contains("First.\nUnresolved\n"));
    check_reader(&output, "left,right");
}

#[test]
fn spf_t05_import_range_and_recompile() {
    for (filename, source, expected) in [
        (
            "paired",
            "@ADA\n(softly)\nFirst.\n\n@BEA ^\nSecond.",
            &["@BEA ^"][..],
        ),
        (
            "ordinary",
            "@ADA\n(softly)\nFirst.\n\n@BEA\nSecond.",
            &[][..],
        ),
        ("orphan", "!An action.\n\n@BEA ^\nSecond.", &[][..]),
    ] {
        let mut fixture = Fixture::new("");
        let import_path = fixture
            .directory
            .join(Path::new(filename).with_extension("fountain"));
        std::fs::write(&import_path, source).unwrap();
        let imported = interchange::import_file(&import_path).unwrap();
        fixture.id = imported.id;
        fixture.workspace.project.items[0].children[0] = imported;
        let item = fixture.item();
        let cue = item.text.lines().position(|line| line == "BEA").unwrap();
        let script = item.script.as_ref().unwrap();
        assert_eq!(script.kind(cue), Element::Character);
        assert_eq!(script.kind(cue + 1), Element::Dialogue);
        assert!(item.text.ends_with("BEA\nSecond."));
        if filename != "orphan" {
            assert_eq!(script.kind(1), Element::Parenthetical);
        }
        if filename == "paired" {
            assert_eq!(ranges(item), std::slice::from_ref(&(0..item.text.len())));
        } else {
            assert!(ranges(item).is_empty());
        }
        let compiled = assert_markers(&mut fixture, expected);
        let individual = fixture.directory.join("Individual.fountain");
        interchange::export_fountain(fixture.item(), &individual).unwrap();
        assert_eq!(
            std::fs::read_to_string(individual).unwrap().trim_end(),
            compiled.trim_end(),
        );
    }
}
