use super::*;
use crate::{SaveMode, Workspace};
use egui::{Event, FullOutput, Modifiers, PointerButton, RawInput, Shape};
use scribbler::{preferences::PageViewChoice, project::Project};
use std::{
    fs,
    path::{Path, PathBuf},
};

const BEFORE: &str = "Before the tables";
const BETWEEN: &str = "Between the tables";
const AFTER: &str = "After the tables";
const FIRST_CELL: &str = "First cell";
const SECOND_CELL: &str = "Second cell";
const RTF: &[u8] = br"{\rtf1\ansi\pard Before the tables\par
\trowd\cellx2400\pard\intbl\b First cell\b0\cell\lastrow\row
\pard Between the tables\par
\trowd\cellx2400\pard\intbl\i Second cell\i0\cell\lastrow\row
\pard After the tables}";

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        let directory =
            std::env::temp_dir().join(format!("scribbler-inline-tables-{}", Uuid::new_v4()));
        fs::create_dir(&directory).unwrap();
        Self(directory)
    }

    fn fixture(&self, name: &str) -> (PathBuf, PathBuf, PathBuf, Uuid) {
        let package = self.0.join(format!("{name}.scriv"));
        let manifest = package.join(format!("{name}.scrivx"));
        let [draft, item, research, trash] = std::array::from_fn::<_, 4, _>(|_| Uuid::new_v4());
        let content = package
            .join("Files/Data")
            .join(item.to_string())
            .join("content.rtf");
        fs::create_dir_all(content.parent().unwrap()).unwrap();
        fs::write(&content, RTF).unwrap();
        fs::write(
            &manifest,
            format!(
                r#"<ScrivenerProject Version="2.0"><Binder>
            <BinderItem UUID="{draft}" Type="DraftFolder"><Title>Draft</Title><Children>
            <BinderItem UUID="{item}" Type="Text"><Title>Tables</Title></BinderItem>
            </Children></BinderItem>
            <BinderItem UUID="{research}" Type="ResearchFolder"><Title>Research</Title></BinderItem>
            <BinderItem UUID="{trash}" Type="TrashFolder"><Title>Trash</Title></BinderItem>
            </Binder></ScrivenerProject>"#,
            ),
        )
        .unwrap();
        (package, manifest, content, item)
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn open(workspace: &mut Workspace, context: &egui::Context, path: &Path, document: Uuid) {
    workspace.choose_project_to_open(context, || Some(path.to_owned()));
    assert!(
        workspace.project.get(document).is_some(),
        "{:?}",
        workspace.problem
    );
    workspace.open_in_pane(Some(document), false);
}

fn frame(workspace: &mut Workspace, context: &egui::Context, events: Vec<Event>) -> FullOutput {
    frame_with_modifiers(workspace, context, events, Modifiers::NONE)
}

fn frame_with_modifiers(
    workspace: &mut Workspace,
    context: &egui::Context,
    events: Vec<Event>,
    modifiers: Modifiers,
) -> FullOutput {
    context.run_ui(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1024.0, 1000.0))),
            events,
            modifiers,
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show_inside(ui, |ui| workspace.editor_content(ui, false));
        },
    )
}

fn galley(output: &FullOutput, text: &str) -> (Pos2, Arc<Galley>) {
    output
        .shapes
        .iter()
        .find_map(|shape| {
            let Shape::Text(shape) = &shape.shape else {
                return None;
            };
            (shape.galley.text() == text).then(|| (shape.pos, shape.galley.clone()))
        })
        .unwrap_or_else(|| panic!("no rendered text {text:?}"))
}

fn paragraph_top(origin: Pos2, gallery: &Galley, paragraph: &str) -> f32 {
    let byte = gallery.text().find(paragraph).unwrap();
    let index = gallery.text()[..byte].chars().count();
    origin.y
        + gallery
            .pos_from_cursor(egui::text::CCursor::new(index))
            .top()
}

fn assert_order(output: &FullOutput, manuscript: &str, first: &str, second: &str) -> Pos2 {
    let (origin, body) = galley(output, manuscript);
    let (first_origin, first_galley) = galley(output, first);
    let (second_origin, second_galley) = galley(output, second);
    let order = [
        paragraph_top(origin, &body, BEFORE),
        first_origin.y,
        paragraph_top(origin, &body, BETWEEN),
        second_origin.y,
        paragraph_top(origin, &body, AFTER),
    ];
    assert!(order.windows(2).all(|pair| pair[0] < pair[1]), "{order:?}");
    assert!(first_galley.job.sections.iter().any(|section| matches!(
        &section.format.font_id.family, egui::FontFamily::Name(name)
        if name.as_ref() == super::super::BOLD_FAMILY
            || name.ends_with(":true:false")
    )));
    assert!(
        second_galley
            .job
            .sections
            .iter()
            .any(|section| section.format.italics
                || matches!(
                    &section.format.font_id.family, egui::FontFamily::Name(name)
                    if name.ends_with(":false:true")
                ))
    );
    first_origin + first_galley.rect.center().to_vec2()
}

#[test]
fn sti_t01_package_and_manifest_render_edit_and_reopen_inline() {
    let directory = TestDirectory::new();
    for route in ["Package", "Manifest"] {
        let (package, manifest, content, document) = directory.fixture(route);
        let manifest_before = fs::read(&manifest).unwrap();
        let context = egui::Context::default();
        super::super::install_fonts(&context);
        let mut workspace = Workspace::blank();
        open(
            &mut workspace,
            &context,
            if route == "Package" {
                &package
            } else {
                &manifest
            },
            document,
        );
        let item = workspace.project.get(document).unwrap();
        let manuscript = item.text.clone();
        assert_eq!(manuscript.trim_end(), [BEFORE, BETWEEN, AFTER].join("\n"));
        let tables = item.rich_text.as_ref().unwrap().tables();
        assert_eq!(tables.len(), 2);
        assert_ne!(tables[0].id, tables[1].id);
        let tables = [tables[0].id, tables[1].id];

        let _ = frame(&mut workspace, &context, Vec::new());
        let output = frame(&mut workspace, &context, Vec::new());
        let click = assert_order(&output, &manuscript, FIRST_CELL, SECOND_CELL);
        for pressed in [true, false] {
            let _ = frame(
                &mut workspace,
                &context,
                vec![
                    Event::PointerMoved(click),
                    Event::PointerButton {
                        pos: click,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        let _ = frame(
            &mut workspace,
            &context,
            vec![Event::Text(" edited ".into())],
        );
        let item = workspace.project.get(document).unwrap();
        assert_eq!(item.text, manuscript);
        let edited = &item.rich_text.as_ref().unwrap().tables()[0].rows()[0][0];
        assert!(edited.contains(" edited "), "{edited:?}");
        let edited = edited.clone();
        let native = directory.0.join(format!("{route}.scbr"));
        assert!(workspace.save_project_with_destination(
            false,
            SaveMode::Manual { snapshots: false },
            |_| Some(native.clone()),
        ));
        assert!(workspace.close_project(&context, egui::ViewportId::ROOT));
        open(&mut workspace, &context, &native, document);
        let saved = Project::read(native).unwrap();
        let item = saved.get(document).unwrap();
        assert_eq!(item.text, manuscript);
        let saved_tables = item.rich_text.as_ref().unwrap().tables();
        assert_eq!([saved_tables[0].id, saved_tables[1].id], tables);
        assert_eq!(saved_tables[0].rows()[0][0], edited);
        assert_eq!(saved_tables[1].rows()[0][0], SECOND_CELL);

        let _ = frame(&mut workspace, &context, Vec::new());
        let output = frame(&mut workspace, &context, Vec::new());
        assert_order(&output, &manuscript, &edited, SECOND_CELL);

        workspace.set_page_choice(
            false,
            PageViewChoice {
                enabled: true,
                facing: false,
            },
        );
        let _ = frame(&mut workspace, &context, Vec::new());
        let output = frame(&mut workspace, &context, Vec::new());
        assert_order(&output, &manuscript, &edited, SECOND_CELL);
        assert_eq!(fs::read(content).unwrap(), RTF);
        assert_eq!(fs::read(manifest).unwrap(), manifest_before);
    }
}

#[test]
fn sti_t01_wrapped_unicode_and_equal_anchors_preserve_character_coordinates() {
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(RawInput::default(), |ui| {
        let text = "Élan avant la première table\nAprès les tables";
        let starts = text.find("Après").unwrap();
        let mut rich = RichText::default();
        let ids = [
            rich.insert_table_at(text, starts - 1, 1, 1).unwrap(),
            rich.insert_table_at(text, starts, 1, 1).unwrap(),
            rich.insert_table_at(text, starts, 1, 1).unwrap(),
        ];
        let plain = |width| {
            let mut job = egui::text::LayoutJob::simple(
                text.into(),
                egui::FontId::monospace(16.0),
                egui::Color32::BLACK,
                width,
            );
            crate::editor_zoom::scale_job(&mut job, 1.5);
            job.wrap.max_width = width;
            ui.fonts_mut(|fonts| fonts.layout_job(job))
        };
        let mut slots = InlineTables::default();
        for width in [100.0, 450.0] {
            let before = plain(width);
            let after = slots.layout(ui, before.clone(), text, Some(&rich), None, false);
            assert_eq!(
                slots
                    .blocks
                    .iter()
                    .map(|block| block.id)
                    .collect::<Vec<_>>(),
                ids
            );
            assert_eq!(after.text(), text);
            for index in 0..=text.chars().count() {
                let cursor = egui::text::CCursor::new(index);
                let coord = after.pos_from_cursor(cursor);
                assert_eq!(after.cursor_from_pos(coord.center().to_vec2()).index, index);
            }
            let cursor = egui::text::CCursor::new(text[..starts].chars().count());
            let reserved: f32 = slots.blocks.iter().map(|block| block.slot.height).sum();
            assert!(
                (after.pos_from_cursor(cursor).top()
                    - before.pos_from_cursor(cursor).top()
                    - reserved)
                    .abs()
                    < 0.01
            );
        }
    });
}

#[test]
fn sti_t01_page_boundaries_reserve_complete_grids_and_read_only_cells() {
    use crate::page_view::{self, Surface, View};
    use scribbler::{
        preferences::PageViewPreferences,
        print::{PageLayout, Paper},
    };

    let context = egui::Context::default();
    let first = "Before\n".repeat(26);
    let text = format!("{first}Between\nAfter");
    let mut rich = RichText::default();
    let normal = rich.insert_table_at(&text, first.len(), 8, 1).unwrap();
    let tall = rich
        .insert_table_at(&text, text.find("After").unwrap(), 32, 1)
        .unwrap();
    rich.table_mut(normal).unwrap().set_cell(0, 0, "Read only");
    let page = PageLayout {
        paper: Paper::PaperbackFiveByEight,
        ..PageLayout::default()
    };
    let preferences = PageViewPreferences::default();
    let editor = Id::new("read-only inline page test");
    let view = View {
        choice: PageViewChoice {
            enabled: true,
            facing: true,
        },
        paper: &page,
        preferences: &preferences,
        surface: Surface::QuickReference,
    };
    let output = context.run_ui(
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1100.0, 2000.0))),
            ..Default::default()
        },
        |ui| {
            egui::CentralPanel::default().show_inside(ui, |ui| {
                page_view::draw(ui, editor, view, |ui, canvas| {
                    let mut blocks = InlineTables::default();
                    let raw = canvas.layout_job(
                        ui,
                        egui::text::LayoutJob::simple(
                            text.clone(),
                            egui::FontId::monospace(16.0),
                            egui::Color32::BLACK,
                            canvas.text_width(),
                        ),
                    );
                    let rendered = blocks.layout(ui, raw, &text, Some(&rich), Some(canvas), false);
                    let [small, large] = blocks.blocks.as_slice() else {
                        panic!("missing table blocks")
                    };
                    assert_eq!(small.id, normal);
                    assert_eq!(large.id, tall);
                    let between = rendered.pos_from_cursor(egui::text::CCursor::new(first.len()));
                    let after = rendered
                        .pos_from_cursor(egui::text::CCursor::new(text.find("After").unwrap()));
                    assert!(
                        small.slot.pos.x > rendered.rows[0].pos.x,
                        "normal block should move to next facing page"
                    );
                    assert!(between.top() >= small.slot.pos.y + small.slot.height);
                    assert!(large.slot.pos.y >= between.bottom());
                    assert!(after.top() >= large.slot.pos.y + large.slot.height);
                    assert!(rendered.rect.bottom() >= after.bottom());
                    blocks.show_read_only(ui, &rich, &text, editor, ui.cursor().min);
                });
            });
        },
    );
    galley(&output, "Read only");
    assert!(context.memory(|memory| memory.focused()).is_none());
}

#[test]
fn rich_text_a05_table_follows_unicode_edit_reopen_split_and_move() {
    use crate::rich_view::{place_caret, table_structure::Cell};
    use scribbler::project::{Item, Kind};

    const PREFIX: &str = "Préface";
    const EDITED_PREFIX: &str = "Pr界🪶face\nAdded paragraph";
    const SPLIT_START: &str = "Start of split document";
    const INSERT_BEFORE: &str = "Original table paragraph";
    const MOVE_BEFORE: &str = "New table paragraph";
    const CELLS: [[&str; 2]; 2] = [["Café", "東京"], ["Second row", "🪶 Quill"]];

    fn click(workspace: &mut Workspace, context: &egui::Context, label: &str) {
        let _ = frame(workspace, context, Vec::new());
        let output = frame(workspace, context, Vec::new());
        let position = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            // The inline table's menu is below the editor toolbar's Table menu.
            .max_by(|left, right| left.y.total_cmp(&right.y))
            .or_else(|| crate::toolbar_icons::control_position(&output, label))
            .unwrap_or_else(|| panic!("no rendered button {label:?}"));
        let _ = frame(workspace, context, vec![Event::PointerMoved(position)]);
        for pressed in [true, false] {
            let _ = frame(
                workspace,
                context,
                vec![Event::PointerButton {
                    pos: position,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
    }

    fn select(context: &egui::Context, document: Uuid, text: &str, bytes: std::ops::Range<usize>) {
        let editor = crate::scrivenings::body_id(document, false);
        let mut state = egui::TextEdit::load_state(context, editor).unwrap();
        let cursor = |byte| egui::text::CCursor::new(text[..byte].chars().count());
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                cursor(bytes.start),
                cursor(bytes.end),
            )));
        state.store(context, editor);
        context.memory_mut(|memory| memory.request_focus(editor));
    }

    fn assert_table(item: &Item, id: Uuid, paragraph: &str) {
        let [table] = item.rich_text.as_ref().unwrap().tables() else {
            panic!("expected one table in {}", item.title);
        };
        assert_eq!(table.id, id);
        assert_eq!(table.anchor(), Some(item.text.find(paragraph).unwrap()));
        assert_eq!(table.row_count(), CELLS.len());
        for (row, expected) in table.rows().iter().zip(CELLS) {
            assert_eq!(row.as_slice(), expected);
        }
    }

    fn assert_display(
        workspace: &mut Workspace,
        context: &egui::Context,
        text: &str,
        preceding: &str,
        following: &str,
    ) {
        let _ = frame(workspace, context, Vec::new());
        let output = frame(workspace, context, Vec::new());
        let (origin, manuscript) = galley(&output, text);
        for cell in CELLS.into_iter().flatten() {
            let (position, value) = galley(&output, cell);
            assert!(paragraph_top(origin, &manuscript, preceding) < position.y);
            assert!(
                position.y + value.rect.bottom() < paragraph_top(origin, &manuscript, following)
            );
        }
    }

    let directory = TestDirectory::new();
    let native = directory.0.join("Table Anchors.scbr");
    let context = egui::Context::default();
    context.enable_accesskit();
    context.global_style_mut(|style| style.animation_time = 0.0);
    super::super::install_fonts(&context);
    let mut workspace = Workspace::blank();
    let trailing = [SPLIT_START, INSERT_BEFORE, MOVE_BEFORE].join("\n");
    let original = format!("{PREFIX}\n{trailing}");
    let mut item = Item::new("Table anchors", Kind::Text);
    item.text = original.clone();
    let document = item.id;
    let draft = workspace.project.items[0].id;
    assert!(workspace.project.insert(item, draft, None));
    workspace.open_in_pane(Some(document), false);
    let _ = frame(&mut workspace, &context, Vec::new());
    let insert = original.find(INSERT_BEFORE).unwrap() + 1;
    select(&context, document, &original, insert..insert);
    click(
        &mut workspace,
        &context,
        "Insert",
    );
    click(&mut workspace, &context, "Insert Table");

    let tables = workspace
        .project
        .get(document)
        .unwrap()
        .rich_text
        .as_ref()
        .unwrap()
        .tables();
    let [table] = tables else {
        panic!("Insert Table should create one table");
    };
    let table = table.id;
    let editor = crate::scrivenings::body_id(document, false);
    for (row, values) in CELLS.into_iter().enumerate() {
        for (column, value) in values.into_iter().enumerate() {
            let _ = frame(&mut workspace, &context, Vec::new());
            let widget = Cell { table, row, column }.widget(editor);
            place_caret(&context, widget, 0);
            let _ = frame(&mut workspace, &context, vec![Event::Text(value.into())]);
        }
    }
    assert_table(
        workspace.project.get(document).unwrap(),
        table,
        INSERT_BEFORE,
    );
    assert_display(
        &mut workspace,
        &context,
        &original,
        SPLIT_START,
        INSERT_BEFORE,
    );

    select(&context, document, &original, "Pr".len()..PREFIX.len());
    let _ = frame(
        &mut workspace,
        &context,
        vec![Event::Paste("界🪶face\nAdded paragraph".into())],
    );
    let edited = format!("{EDITED_PREFIX}\n{trailing}");
    let item = workspace.project.get(document).unwrap();
    assert_eq!(item.text, edited);
    assert_table(item, table, INSERT_BEFORE);
    assert_display(
        &mut workspace,
        &context,
        &edited,
        SPLIT_START,
        INSERT_BEFORE,
    );

    assert!(workspace.save_project_with_destination(
        false,
        SaveMode::Manual { snapshots: false },
        |_| Some(native.clone()),
    ));
    assert!(workspace.close_project(&context, egui::ViewportId::ROOT));
    open(&mut workspace, &context, &native, document);
    let item = workspace.project.get(document).unwrap();
    assert_eq!(item.text, edited);
    assert_table(item, table, INSERT_BEFORE);
    assert_display(
        &mut workspace,
        &context,
        &edited,
        SPLIT_START,
        INSERT_BEFORE,
    );

    let split = edited.find(SPLIT_START).unwrap();
    select(&context, document, &edited, split..split);
    let modifiers = Modifiers::COMMAND | Modifiers::ALT;
    let _ = frame_with_modifiers(
        &mut workspace,
        &context,
        vec![Event::Key {
            key: egui::Key::K,
            physical_key: Some(egui::Key::K),
            pressed: true,
            repeat: false,
            modifiers,
        }],
        modifiers,
    );
    let suffix = workspace.selected.unwrap();
    assert_ne!(suffix, document);
    let first = workspace.project.get(document).unwrap();
    assert_eq!(first.text, EDITED_PREFIX);
    assert!(
        first
            .rich_text
            .as_ref()
            .is_none_or(|rich| rich.tables().is_empty())
    );
    let second = workspace.project.get(suffix).unwrap();
    assert_eq!(second.text, trailing);
    assert_table(second, table, INSERT_BEFORE);
    assert_display(
        &mut workspace,
        &context,
        &trailing,
        SPLIT_START,
        INSERT_BEFORE,
    );

    let destination = trailing.find(MOVE_BEFORE).unwrap() + 1;
    select(&context, suffix, &trailing, destination..destination);
    click(&mut workspace, &context, "Table");
    click(&mut workspace, &context, "Move to Cursor Paragraph");
    let moved = workspace.project.get(suffix).unwrap();
    assert_eq!(moved.text, trailing);
    assert_table(moved, table, MOVE_BEFORE);
    assert_display(
        &mut workspace,
        &context,
        &trailing,
        INSERT_BEFORE,
        MOVE_BEFORE,
    );
}
