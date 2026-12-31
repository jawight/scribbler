use super::*;
use crate::{Workspace, rich_view, scrivenings};
use eframe::egui::{Context, Event, Key, Modifiers, RawInput};
use scribbler::project::Project;

struct Fixture {
    workspace: Workspace,
    context: Context,
    id: Uuid,
    lead: Uuid,
    caption: Uuid,
    heading: Uuid,
    emphasis: Uuid,
}

impl Fixture {
    fn new(text: &str) -> Self {
        let mut workspace = Workspace::blank();
        let id = workspace.selected.unwrap();
        workspace.project.get_mut(id).unwrap().text = text.into();
        let library = &mut workspace.project.formatting;
        let lead = library.save_style("Lead", StyleKind::Paragraph, CharacterFormat::default());
        let caption = library.save_style(
            "Caption",
            StyleKind::ParagraphAndCharacter,
            CharacterFormat {
                bold: true,
                ..Default::default()
            },
        );
        let heading =
            library.save_style("heading", StyleKind::Paragraph, CharacterFormat::default());
        let emphasis = library.save_style(
            "Emphasis",
            StyleKind::Character,
            CharacterFormat {
                italic: true,
                ..Default::default()
            },
        );
        for style in &mut library.styles {
            if style.kind.is_paragraph() {
                let indent = if style.id == lead { 100 } else { 400 };
                style.paragraph = Some(ParagraphFormat {
                    left_inset_twips: indent,
                    ..Default::default()
                });
            }
        }
        library.styles[0].next_style = Some(caption);
        Self {
            workspace,
            context: Context::default(),
            id,
            lead,
            caption,
            heading,
            emphasis,
        }
    }

    fn item(&self) -> &Item {
        self.workspace.project.get(self.id).unwrap()
    }

    fn style(&mut self, id: Uuid) -> &mut NamedStyle {
        self.workspace
            .project
            .formatting
            .styles
            .iter_mut()
            .find(|style| style.id == id)
            .unwrap()
    }

    fn apply(&mut self, id: Uuid, range: Range<usize>) {
        let library = self.workspace.project.formatting.clone();
        let item = self.workspace.project.get_mut(self.id).unwrap();
        assert!(library.apply_style(
            id,
            item.rich_text.get_or_insert_with(Default::default),
            &item.text,
            range
        ));
    }

    fn format(&mut self, range: Range<usize>, change: FormatChange) {
        let item = self.workspace.project.get_mut(self.id).unwrap();
        item.rich_text
            .as_mut()
            .unwrap()
            .apply(&item.text, range, change);
    }

    fn font(&mut self, range: Range<usize>, family: &str, half_points: u16) {
        let item = self.workspace.project.get_mut(self.id).unwrap();
        item.rich_text.as_mut().unwrap().apply_font(
            &item.text,
            range,
            FontFormat {
                family: family.into(),
                half_points,
            },
        );
    }

    fn draw(&mut self, events: Vec<Event>) {
        let modifiers = events
            .iter()
            .find_map(|event| match event {
                Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        let _ = self.context.run_ui(
            RawInput {
                events,
                modifiers,
                ..Default::default()
            },
            |ui| {
                self.workspace.find.begin_window(ui.ctx());
                self.workspace.editor_content(ui, false);
                self.workspace.find.end_window(ui.ctx());
            },
        );
    }

    fn caret(&mut self, byte: usize) {
        let chars = self.item().text[..byte].chars().count();
        rich_view::place_caret(&self.context, scrivenings::body_id(self.id, false), chars);
        self.draw(vec![]);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.draw(vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }]);
    }

    fn enter(&mut self) {
        self.key(Key::Enter, Modifiers::NONE);
    }

    fn type_marker(&mut self) {
        self.draw(vec![Event::Text("!".into())]);
    }

    fn attrs_at(&self, byte: usize) -> Attributes {
        let item = self.item();
        item.rich_text
            .as_ref()
            .map_or_else(Attributes::default, |rich| {
                Attributes::at(rich, byte, paragraph_start(item, byte))
            })
    }

    fn cursor(&self) -> Range<usize> {
        rich_view::cursor_bytes(
            &self.context,
            scrivenings::body_id(self.id, false),
            &self.item().text,
        )
        .unwrap()
    }

    fn reopen(&mut self) {
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join(format!("paragraph-style-{}.scribbler", Uuid::new_v4()));
        self.workspace.project.write(&path).unwrap();
        let reopened = Project::read(&path);
        std::fs::remove_file(&path).unwrap();
        self.workspace.project = reopened.unwrap();
    }
}

#[test]
fn enps_t01_only_paragraph_targets_are_available_and_next_style_reopens() {
    let mut fixture = Fixture::new("Lead");
    let library = &fixture.workspace.project.formatting;
    let names: Vec<_> = paragraph_targets(library)
        .into_iter()
        .map(|style| style.name.as_str())
        .collect();
    assert_eq!(names, ["Caption", "heading", "Lead"]);
    let lead = Settings {
        next: Choice::Existing(fixture.caption),
        ..Default::default()
    };
    lead.apply(fixture.style(fixture.lead), None);
    Settings::default().apply(fixture.style(fixture.caption), None);
    fixture.reopen();
    let target = fixture.style(fixture.lead).next_style;
    assert_eq!(target, Some(fixture.caption));
    assert_eq!(fixture.style(fixture.caption).next_style, None);
    assert_eq!(
        Settings::existing(
            fixture.style(fixture.emphasis),
            &FormattingLibrary::default()
        )
        .next,
        Choice::None
    );
}

#[test]
fn enps_t02_return_applies_next_style_then_none() {
    let mut fixture = Fixture::new("Lead");
    fixture.apply(fixture.lead, 0..4);
    fixture.draw(vec![]);
    fixture.caret(4);
    fixture.enter();
    assert_eq!(fixture.item().text, "Lead\n");
    fixture.type_marker();
    assert_eq!(
        fixture.attrs_at(5).character.paragraph_named_style,
        Some(fixture.caption)
    );
    assert!(fixture.attrs_at(5).character.bold);
    fixture.enter();
    fixture.type_marker();
    assert_eq!(fixture.item().text, "Lead\n!\n!");
    assert_eq!(fixture.attrs_at(7).character, CharacterFormat::default());
    assert_eq!(
        fixture.attrs_at(0).character.paragraph_named_style,
        Some(fixture.lead)
    );
}

#[test]
fn enps_t02_enter_and_typing_in_one_frame_use_destination() {
    let mut fixture = Fixture::new("Lead\nafter");
    fixture.apply(fixture.lead, 0..4);
    fixture.draw(vec![]);
    fixture.caret(4);
    fixture.draw(vec![
        Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        },
        Event::Text("!".into()),
    ]);
    assert_eq!(fixture.item().text, "Lead\n!\nafter");
    assert_eq!(
        fixture.attrs_at(5).character.paragraph_named_style,
        Some(fixture.caption)
    );
    assert_eq!(
        fixture.attrs_at(6).character.paragraph_named_style,
        Some(fixture.caption)
    );
}

#[test]
fn enps_t03_self_repeat_preserves_direct_formatting_and_uses_identity() {
    for self_choice in [Choice::ThisStyle, Choice::None] {
        let mut fixture = Fixture::new("Lead");
        let choice = if self_choice == Choice::None {
            Choice::Existing(fixture.lead)
        } else {
            self_choice
        };
        Settings {
            next: choice,
            ..Default::default()
        }
        .apply(fixture.style(fixture.lead), None);
        fixture.apply(fixture.lead, 0..4);
        fixture.format(3..4, FormatChange::Underline(true));
        fixture.font(3..4, "Courier", 35);
        fixture.draw(vec![]);
        fixture.caret(4);
        fixture.enter();
        fixture.type_marker();
        let marker = fixture.attrs_at(5);
        assert_eq!(
            marker.character.paragraph_style_identity(),
            Some(fixture.lead)
        );
        assert!(marker.character.underline);
        assert_eq!(marker.font.unwrap().half_points, 35);
    }
}

#[test]
fn enps_t04_interior_return_preserves_the_suffix_and_end_return_formats_terminator() {
    let mut split = Fixture::new("Lead tail");
    split.apply(split.lead, 0..9);
    split.format(5..9, FormatChange::Italic(true));
    split.draw(vec![]);
    split.caret(5);
    split.enter();
    assert_eq!(split.item().text, "Lead \ntail");
    assert_eq!(
        split.attrs_at(6).character.paragraph_named_style,
        Some(split.lead)
    );
    assert!(split.attrs_at(6).character.italic);
    assert_eq!(split.attrs_at(6).paragraph.unwrap().left_inset_twips, 100);

    let mut last = Fixture::new("Lead\nafter");
    last.apply(last.lead, 0..4);
    last.draw(vec![]);
    last.caret(4);
    last.enter();
    assert_eq!(last.item().text, "Lead\n\nafter");
    assert_eq!(
        last.attrs_at(4).character.paragraph_named_style,
        Some(last.lead)
    );
    assert_eq!(
        last.attrs_at(5).character.paragraph_named_style,
        Some(last.caption)
    );
    last.type_marker();
    assert_eq!(last.item().text, "Lead\n!\nafter");
    assert_eq!(
        last.attrs_at(5).character.paragraph_named_style,
        Some(last.caption)
    );
}

#[test]
fn enps_t05_character_overlays_and_font_inclusion_follow_the_destination() {
    for trial in 0..6 {
        let mut fixture = Fixture::new("Lead");
        let destination = match trial {
            0 | 4 => Some(fixture.heading),
            1 | 5 => Some(fixture.caption),
            _ => None,
        };
        fixture.style(fixture.lead).next_style = destination;
        if let Some(destination) = destination {
            let style = fixture.style(destination);
            style.font = Some(FontFormat {
                family: "Georgia".into(),
                half_points: 44,
            });
            style.include_font_family = trial == 0 || trial == 4;
            style.include_font_size = trial == 1 || trial == 5;
        }
        if trial != 3 {
            fixture.apply(fixture.lead, 0..4);
        }
        fixture.apply(fixture.emphasis, 1..4);
        if trial < 4 {
            fixture.font(1..4, "Courier", 32);
        }
        fixture.format(1..4, FormatChange::HeadingLevel(1));
        fixture.draw(vec![]);
        fixture.caret(4);
        fixture.enter();
        fixture.type_marker();
        let marker = fixture.attrs_at(5);
        assert_eq!(marker.character.paragraph_named_style, destination);
        let style = matches!(trial, 0 | 3 | 4).then_some(fixture.emphasis);
        assert_eq!(marker.character.named_style, style);
        assert_eq!(marker.character.italic, style.is_some());
        assert_eq!(marker.character.bold, matches!(trial, 1 | 5));
        if destination.is_some() {
            assert_eq!(marker.character.heading_level, None);
        }
        let font = marker.font.map(|font| (font.family, font.half_points));
        assert_eq!(
            font,
            match trial {
                0 => Some(("Georgia".into(), 32)),
                1 => Some(("Courier".into(), 44)),
                2 => None,
                3 => Some(("Courier".into(), 32)),
                4 => Some(("Georgia".into(), default_font().half_points)),
                _ => Some((default_font().family, 44)),
            }
        );
        assert_eq!(
            fixture.attrs_at(3).character.named_style,
            Some(fixture.emphasis)
        );
    }
}

#[test]
fn enps_t06_reopened_associations_follow_renames_and_clear_on_delete() {
    let mut fixture = Fixture::new("Lead\nOther");
    fixture.apply(fixture.lead, 0..4);
    fixture.apply(fixture.heading, 5..10);
    fixture.style(fixture.heading).next_style = Some(fixture.emphasis);
    fixture.reopen();
    fixture.draw(vec![]);
    fixture.caret(10);
    fixture.enter();
    fixture.type_marker();
    assert_eq!(fixture.attrs_at(11).character, CharacterFormat::default());
    let caption = fixture.caption;
    fixture.style(caption).name = "Renamed".into();
    fixture.reopen();
    fixture.caret(4);
    fixture.enter();
    fixture.type_marker();
    assert_eq!(
        fixture.attrs_at(5).character.paragraph_named_style,
        Some(caption)
    );
    assert_eq!(fixture.style(caption).name, "Renamed");
    assert!(fixture.workspace.project.formatting.remove_style(caption));
    assert_eq!(fixture.style(fixture.lead).next_style, None);
    fixture.caret(4);
    fixture.enter();
    fixture.type_marker();
    assert_eq!(fixture.attrs_at(5).character, CharacterFormat::default());
}

#[test]
fn enps_t07_positioning_in_a_trailing_blank_does_not_edit_the_document() {
    let mut fixture = Fixture::new("Lead\n");
    fixture.apply(fixture.lead, 0..4);
    fixture.draw(vec![]);
    let original = fixture.item().clone();
    fixture.caret(5);
    assert_eq!(fixture.item(), &original);
    let typing = blank_typing(fixture.item(), &fixture.workspace.project.formatting, 5).unwrap();
    assert_eq!(
        typing.character.paragraph_named_style,
        Some(fixture.caption)
    );
    fixture.type_marker();
    assert_eq!(
        fixture.attrs_at(5).character.paragraph_named_style,
        Some(fixture.caption)
    );

    let mut empty = Fixture::new("");
    empty.draw(vec![]);
    empty.caret(0);
    empty.type_marker();
    assert_eq!(empty.item().text, "!");
    assert_eq!(empty.attrs_at(0).character, CharacterFormat::default());
}

#[test]
fn enps_t08_ordinary_undo_and_redo_restore_split_text_and_formatting() {
    for (text, at) in [("Lead", 4), ("Lead\nafter", 4), ("Lead tail", 4)] {
        let mut fixture = Fixture::new(text);
        fixture.apply(fixture.lead, 0..4);
        fixture.draw(vec![]);
        fixture.caret(at);
        let before = fixture.item().rich_text.clone();
        fixture.enter();
        let split = fixture.item().text.clone();
        let split_format = fixture.item().rich_text.clone();
        assert_eq!(fixture.cursor(), at + 1..at + 1);

        fixture.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(fixture.item().text, text);
        assert_eq!(fixture.item().rich_text, before);
        assert_eq!(fixture.cursor(), at..at);
        fixture.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
        assert_eq!(fixture.item().text, split);
        assert_eq!(fixture.item().rich_text, split_format);
        assert_eq!(fixture.cursor(), at + 1..at + 1);

        fixture.type_marker();
        let typed = fixture.item().text.clone();
        let typed_format = fixture.item().rich_text.clone();
        fixture.key(Key::Z, Modifiers::COMMAND);
        assert_eq!(
            fixture.item().text,
            text,
            "Return and immediate typing form one undo group"
        );
        assert_eq!(fixture.item().rich_text, before);
        assert_eq!(fixture.cursor(), at..at);
        fixture.key(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
        assert_eq!(fixture.item().text, typed);
        assert_eq!(fixture.item().rich_text, typed_format);
        assert_eq!(fixture.cursor(), at + 2..at + 2);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn enps_t06_imported_links_participate_immediately() {
    use std::{fs, path::Path};

    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("next-style-import-{}.scriv", Uuid::new_v4()));
    let id = Uuid::new_v4();
    let body = root.join("Files/Data").join(id.to_string());
    fs::create_dir_all(&body).unwrap();
    fs::write(
        body.join("content.rtf"),
        r"{\rtf1\ansi <$Scr_Ps::0>Lead<!$Scr_Ps::0>}",
    )
    .unwrap();
    fs::write(body.join("content.styles"), "lead").unwrap();
    fs::write(root.join("Files/styles.xml"), r#"<Styles>
        <Style ID="lead" Name="Lead" Type="Para"><Next>caption</Next></Style>
        <Style ID="caption" Name="Caption" Type="Para+Char"><Format><![CDATA[{\rtf1\ansi\b C}]]></Format></Style>
    </Styles>"#).unwrap();
    let manifest = root.join("Fixture.scrivx");
    fs::write(
        &manifest,
        format!(
            r#"<ScrivenerProject Version="2.0"><Binder>
        <BinderItem UUID="{}" Type="DraftFolder"><Title>Draft</Title><Children>
            <BinderItem UUID="{id}" Type="Text"><Title>Lead</Title></BinderItem>
        </Children></BinderItem>
        <BinderItem UUID="{}" Type="ResearchFolder"><Title>Research</Title></BinderItem>
        <BinderItem UUID="{}" Type="TrashFolder"><Title>Trash</Title></BinderItem>
    </Binder></ScrivenerProject>"#,
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4()
        ),
    )
    .unwrap();
    let imported = scribbler::interchange::open_scrivener_with_warnings(&manifest);
    fs::remove_dir_all(root).unwrap();
    let mut fixture = Fixture::new("");
    fixture.workspace.project = imported.unwrap().project;
    fixture.workspace.select_first();
    fixture.id = fixture.workspace.selected.unwrap();
    let caption = fixture
        .workspace
        .project
        .formatting
        .styles
        .iter()
        .find(|style| style.name == "Caption")
        .unwrap()
        .id;
    assert_eq!(fixture.item().text, "Lead");
    fixture.draw(vec![]);
    fixture.caret(4);
    fixture.enter();
    fixture.type_marker();
    assert_eq!(fixture.item().text, "Lead\n!");
    assert_eq!(
        fixture.attrs_at(5).character.paragraph_named_style,
        Some(caption)
    );
    assert!(fixture.attrs_at(5).character.bold);
}
