use super::*;
use crate::style_selection;
use scribbler::rich_text::AnnotationKind;

fn clipboard(output: egui::FullOutput) -> Vec<String> {
    output
        .platform_output
        .commands
        .into_iter()
        .map(|command| match command {
            egui::OutputCommand::CopyText(text) => text,
            other => panic!("unexpected clipboard output: {other:?}"),
        })
        .collect()
}

fn menu_copy(fixture: &mut Manuscript) -> Vec<String> {
    fixture.click("Edit");
    clipboard(fixture.click("Copy"))
}

fn shortcut_copy(fixture: &mut Manuscript) -> Vec<String> {
    clipboard(fixture.draw(
        vec![Event::Key {
            key: Key::C,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }],
        false,
    ))
}

fn matching_style(fixture: &mut Manuscript) -> Uuid {
    fixture.workspace.project.formatting.save_style(
        "Matching",
        StyleKind::Character,
        CharacterFormat::default(),
    )
}

fn select_all_style(fixture: &mut Manuscript) {
    fixture.draw_command(vec![], Some(Command::AllStyle));
    fixture.draw(vec![], false);
}

#[test]
fn e_cds_01_menu_and_shortcut_copy_current_ranges_in_order() {
    let mut fixture = Manuscript::new("before Alpha gap Beta after");
    let matching = matching_style(&mut fixture);
    fixture.apply(fixture.body, matching, "Alpha");
    fixture.apply(fixture.body, matching, "Beta");
    fixture.draw(vec![], false);
    let original = fixture.workspace.project.clone();

    fixture.caret_in("Beta");
    select_all_style(&mut fixture);
    let parts = style_selection::selected_parts(&fixture.context);
    assert_eq!(menu_copy(&mut fixture), ["Alpha\nBeta"]);
    assert_eq!(style_selection::selected_parts(&fixture.context), parts);

    fixture.caret_in("Alpha");
    select_all_style(&mut fixture);
    assert_eq!(shortcut_copy(&mut fixture), ["Alpha\nBeta"]);
    assert_eq!(
        clipboard(fixture.draw(vec![Event::Copy], false)),
        ["Alpha\nBeta"]
    );
    assert_eq!(style_selection::selected_parts(&fixture.context), parts);
    assert_eq!(fixture.workspace.project, original);
}

#[test]
fn e_cds_02_selected_terminators_and_one_join_are_retained() {
    let mut fixture = Manuscript::new("Alpha\nOther\nBeta\nLast");
    fixture.apply(fixture.body, fixture.quote, "Alpha");
    fixture.apply(fixture.body, fixture.quote, "Beta");
    fixture.draw(vec![], false);
    fixture.caret_in("Beta");
    select_all_style(&mut fixture);
    assert_eq!(
        style_selection::selected_parts(&fixture.context),
        [(fixture.body, 0..6), (fixture.body, 12..17)]
    );
    assert_eq!(menu_copy(&mut fixture), ["Alpha\n\nBeta\n"]);
}

#[test]
fn e_cds_03_rich_copy_clips_emphasis_and_notes_without_undo() {
    let mut fixture = Manuscript::new("Alpha gap Beta");
    let matching = matching_style(&mut fixture);
    fixture.apply(fixture.body, matching, "Alpha");
    fixture.apply(fixture.body, matching, "Beta");
    let item = fixture.workspace.project.get_mut(fixture.body).unwrap();
    let rich = item.rich_text.as_mut().unwrap();
    rich.apply(&item.text, 1..4, FormatChange::Bold(true));
    rich.add_annotation(&item.text, 0..14, AnnotationKind::Footnote, "Source note")
        .unwrap();
    let original = fixture.workspace.project.clone();

    fixture.draw(vec![], false);
    fixture.caret_in("Alpha");
    select_all_style(&mut fixture);
    let undo = |fixture: &Manuscript| {
        let body = scrivenings::body_id(fixture.body, false);
        let state = egui::TextEdit::load_state(&fixture.context, body).unwrap();
        let mut undoer = state.undoer();
        let mut current = (
            state.cursor.char_range().unwrap(),
            fixture
                .workspace
                .project
                .get(fixture.body)
                .unwrap()
                .text
                .clone(),
        );
        let mut points = Vec::new();
        while let Some(previous) = undoer.undo(&current) {
            if previous == &current {
                break;
            }
            current = previous.clone();
            points.push(current.clone());
        }
        points
    };
    let history = undo(&fixture);
    assert_eq!(menu_copy(&mut fixture), ["Alpha\nBeta"]);
    let copied = fixture.context.data(|data| {
        data.get_temp::<crate::rich_clipboard::ManuscriptSelection>(egui::Id::new(
            "ordinary copy test",
        ))
        .unwrap()
    });
    assert_eq!(copied.text, "Alpha\nBeta");
    assert!(copied.styles.iter().any(|style| style.id == matching));
    let formatting = copied.rich.unwrap();
    assert!(!formatting.format_at(0).bold);
    assert!(formatting.format_at(1).bold);
    assert!(!formatting.format_at(6).bold);
    assert_eq!(fixture.workspace.project, original);
    assert_eq!(undo(&fixture), history);
    assert_eq!(
        formatting
            .annotations()
            .iter()
            .map(|note| (note.range.clone(), note.body.as_str()))
            .collect::<Vec<_>>(),
        [(0..5, "Source note"), (6..10, "Source note")],
    );
}

#[test]
fn e_cds_04_scrivenings_copies_displayed_members_only() {
    let mut fixture = Manuscript::new("First Alpha tail");
    let first = fixture.body;
    let mut last = Item::new("Last", Kind::Text);
    last.text = "Before Beta after".into();
    let last_id = last.id;
    let mut outside = Item::new("Outside", Kind::Text);
    outside.text = "Outside Delta".into();
    let outside_id = outside.id;
    let mut group = Item::new("Manuscript", Kind::Folder);
    let group_id = group.id;
    group
        .children
        .push(fixture.workspace.project.items[0].children.remove(0));
    group.children.push(last);
    fixture.workspace.project.items[0]
        .children
        .extend([group, outside]);
    let matching = matching_style(&mut fixture);
    fixture.apply(first, matching, "Alpha");
    fixture.apply(last_id, matching, "Beta");
    fixture.apply(outside_id, matching, "Delta");
    fixture.workspace.open_in_pane(Some(group_id), false);
    fixture.workspace.open_in_pane(Some(outside_id), true);
    fixture.workspace.continuous[0] = true;
    fixture.workspace.preferences.scrivenings.include_group_text = false;
    fixture.draw(vec![], false);
    fixture.focus(last_id, false, 10, 10);
    fixture.draw(vec![], false);
    select_all_style(&mut fixture);
    assert_eq!(
        style_selection::selected_parts(&fixture.context),
        [(first, 6..11), (last_id, 7..11)]
    );
    assert_eq!(shortcut_copy(&mut fixture), ["Alpha\nBeta"]);
    assert!(
        rich_view::cursor_bytes(
            &fixture.context,
            scrivenings::body_id(outside_id, true),
            "Outside Delta",
        )
        .is_none_or(|range| range.is_empty())
    );
}

#[test]
fn e_cds_05_empty_and_caret_only_leave_existing_clipboard_untouched() {
    for text in ["Alpha Beta", ""] {
        let mut fixture = Manuscript::new(text);
        fixture.draw(vec![], false);
        fixture.focus(fixture.body, false, 0, 0);
        fixture.draw(vec![], false);
        assert!(menu_copy(&mut fixture).is_empty());
        assert!(clipboard(fixture.draw(vec![Event::Copy], false)).is_empty());
    }
}

#[test]
fn e_cds_06_new_active_pane_uses_only_its_current_selection() {
    let mut fixture = Manuscript::new("Alpha gap Beta");
    let matching = matching_style(&mut fixture);
    fixture.apply(fixture.body, matching, "Alpha");
    fixture.apply(fixture.body, matching, "Beta");
    let mut other = Item::new("Other", Kind::Text);
    other.text = "New pane".into();
    let other_id = other.id;
    fixture.workspace.project.items[0].children.push(other);
    fixture.workspace.open_in_pane(Some(other_id), true);
    fixture.draw(vec![], false);
    fixture.caret_in("Beta");
    select_all_style(&mut fixture);
    let original = fixture.workspace.project.clone();

    fixture.focus(other_id, true, 0, 0);
    fixture.draw(vec![], false);
    assert!(menu_copy(&mut fixture).is_empty());
    fixture.focus(other_id, true, 0, 3);
    fixture.draw(vec![], false);
    assert_eq!(menu_copy(&mut fixture), ["New"]);
    assert_eq!(fixture.workspace.project, original);
}

#[test]
fn e_cds_06_changed_member_hash_blocks_old_range_clipboard_writes() {
    let mut fixture = Manuscript::new("Alpha gap Beta");
    let matching = matching_style(&mut fixture);
    fixture.apply(fixture.body, matching, "Alpha");
    fixture.apply(fixture.body, matching, "Beta");
    fixture.draw(vec![], false);
    fixture.caret_in("Alpha");
    select_all_style(&mut fixture);
    fixture
        .workspace
        .project
        .get_mut(fixture.body)
        .unwrap()
        .text
        .replace_range(6..9, "new");
    assert!(clipboard(fixture.draw(vec![Event::Copy], false)).is_empty());
    assert!(menu_copy(&mut fixture).is_empty());
}
