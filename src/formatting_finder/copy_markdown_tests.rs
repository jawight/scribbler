use super::*;
use crate::style_selection;
use scribbler::rich_text::{AnnotationKind, IMAGE_MARKER, ImageSource};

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

fn copy_from_menu(fixture: &mut Manuscript) -> Vec<String> {
    fixture.click("Edit");
    clipboard(fixture.click("Copy as Markdown"))
}

fn select_style(fixture: &mut Manuscript, phrase: &str) {
    fixture.caret_in(phrase);
    fixture.draw_command(vec![], Some(Command::AllStyle));
    fixture.draw(vec![], false);
}

fn neutral_matches(fixture: &mut Manuscript, phrases: &[&str]) {
    let style = fixture.workspace.project.formatting.save_style(
        "Neutral",
        StyleKind::Character,
        CharacterFormat::default(),
    );
    for phrase in phrases {
        fixture.apply(fixture.body, style, phrase);
    }
}

#[test]
fn e_csm_01_copies_only_selected_plain_text_without_moving_selection() {
    let mut fixture = Manuscript::new("before Alpha middle Beta after");
    fixture.draw(vec![], false);
    fixture.focus(fixture.body, false, 7, 12);
    let original = fixture.workspace.project.clone();
    assert_eq!(copy_from_menu(&mut fixture), ["Alpha"]);
    assert_eq!(fixture.selected(fixture.body, false), "Alpha");
    assert_eq!(fixture.workspace.project, original);

    // Ordinary Copy remains on its existing path.
    assert_eq!(clipboard(fixture.draw(vec![Event::Copy], false)), ["Alpha"]);
}

#[test]
fn e_csm_02_discontiguous_matches_copy_in_document_order_from_either_match() {
    let mut fixture = Manuscript::new("before Alpha middle Beta after");
    neutral_matches(&mut fixture, &["Alpha", "Beta"]);
    fixture.draw(vec![], false);
    let original = fixture.workspace.project.clone();
    for origin in ["Beta", "Alpha"] {
        select_style(&mut fixture, origin);
        let ranges = style_selection::selected_parts(&fixture.context);
        assert_eq!(ranges.len(), 2);
        assert_eq!(copy_from_menu(&mut fixture), ["Alpha\n\nBeta"]);
        assert_eq!(style_selection::selected_parts(&fixture.context), ranges);
        assert_eq!(fixture.workspace.project, original);
    }
}

#[test]
fn e_csm_03_paragraph_terminators_are_retained_without_extra_blank_lines() {
    let mut fixture = Manuscript::new("Alpha\nOther\nBeta\nLast");
    for phrase in ["Alpha", "Beta"] {
        fixture.apply(fixture.body, fixture.quote, phrase);
    }
    fixture.draw(vec![], false);
    select_style(&mut fixture, "Beta");
    assert_eq!(
        style_selection::selected_parts(&fixture.context),
        [(fixture.body, 0..6), (fixture.body, 12..17)]
    );
    assert_eq!(copy_from_menu(&mut fixture), ["Alpha\n\nBeta\n"]);
}

#[test]
fn e_csm_04_converts_emphasis_and_keeps_preserved_markup_literal() {
    let mut fixture = Manuscript::new("Alpha between Beta and *raw*");
    neutral_matches(&mut fixture, &["Alpha", "Beta", "*raw*"]);
    let item = fixture.workspace.project.get_mut(fixture.body).unwrap();
    let rich = item.rich_text.as_mut().unwrap();
    rich.apply(&item.text, 0..5, FormatChange::Bold(true));
    rich.apply(&item.text, 14..18, FormatChange::Italic(true));
    let raw = item.text.find("*raw*").unwrap();
    rich.set_preserved_formatting(&item.text, raw..raw + 5, true);
    fixture.draw(vec![], false);
    select_style(&mut fixture, "Beta");
    assert_eq!(
        copy_from_menu(&mut fixture),
        ["**Alpha**\n\n*Beta*\n\n*raw*"]
    );
}

#[test]
fn e_csm_05_copies_linked_footnotes_and_omits_comments_and_images() {
    let mut fixture = Manuscript::new("Visible COMMENT tail");
    let item = fixture.workspace.project.get_mut(fixture.body).unwrap();
    let rich = item.rich_text.get_or_insert_with(Default::default);
    assert!(
        rich.add_annotation(&item.text, 7..15, AnnotationKind::InlineAnnotation, "")
            .is_some()
    );
    assert!(
        rich.add_annotation(
            &item.text,
            0..7,
            AnnotationKind::Comment,
            "hidden linked comment"
        )
        .is_some()
    );
    assert!(
        rich.add_annotation(
            &item.text,
            16..20,
            AnnotationKind::Footnote,
            "A linked note."
        )
        .is_some()
    );
    assert!(
        rich.insert_inline_image(
            &mut item.text,
            20..20,
            "image".into(),
            ImageSource::Embedded("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jfZ0AAAAASUVORK5CYII=".into())
        )
        .is_some()
    );
    let end = item.text.len();
    fixture.draw(vec![], false);
    fixture.focus(fixture.body, false, 0, end);
    let copied = copy_from_menu(&mut fixture);
    assert_eq!(copied, ["Visible tail[^cf1]\n\n[^cf1]: A linked note."]);
    assert!(!copied[0].contains(IMAGE_MARKER));
}

#[test]
fn e_csm_06_caret_only_disables_the_menu_and_emits_no_clipboard_write() {
    let mut fixture = Manuscript::new("Alpha Beta");
    fixture.draw(vec![], false);
    fixture.focus(fixture.body, false, 0, 5);
    assert_eq!(copy_from_menu(&mut fixture), ["Alpha"]);
    fixture.focus(fixture.body, false, 2, 2);
    fixture.draw(vec![], false);
    assert!(!fixture.workspace.find.formatting.copy_markdown_available);
    assert!(copy_from_menu(&mut fixture).is_empty());
    assert_eq!(fixture.selection(fixture.body, false), 2..2);
}

#[test]
fn e_csm_stale_multi_range_selection_never_copies_changed_text() {
    let mut fixture = Manuscript::new("Alpha gap Beta");
    neutral_matches(&mut fixture, &["Alpha", "Beta"]);
    fixture.draw(vec![], false);
    select_style(&mut fixture, "Alpha");
    fixture
        .workspace
        .project
        .get_mut(fixture.body)
        .unwrap()
        .text
        .replace_range(6..9, "new");
    assert!(copy_from_menu(&mut fixture).is_empty());
}

#[test]
fn e_csm_same_pane_scrivenings_copies_matches_across_members() {
    let mut fixture = Manuscript::new("First Alpha tail");
    let first = fixture.body;
    let mut last = Item::new("Last", Kind::Text);
    last.text = "Before Beta after".into();
    let last_id = last.id;
    let mut group = Item::new("Manuscript", Kind::Folder);
    let group_id = group.id;
    group
        .children
        .push(fixture.workspace.project.items[0].children.remove(0));
    group.children.push(last);
    fixture.workspace.project.items[0].children.push(group);
    let style = fixture.workspace.project.formatting.save_style(
        "Neutral",
        StyleKind::Character,
        CharacterFormat::default(),
    );
    fixture.apply(first, style, "Alpha");
    fixture.apply(last_id, style, "Beta");
    fixture.workspace.open_in_pane(Some(group_id), false);
    fixture.workspace.continuous[0] = true;
    fixture.workspace.preferences.scrivenings.include_group_text = false;
    fixture.draw(vec![], false);
    fixture.focus(last_id, false, 10, 10);
    fixture.draw(vec![], false);
    fixture.draw_command(vec![], Some(Command::AllStyle));
    fixture.draw(vec![], false);
    assert_eq!(
        style_selection::selected_parts(&fixture.context),
        [(first, 6..11), (last_id, 7..11)]
    );
    assert_eq!(copy_from_menu(&mut fixture), ["Alpha\n\nBeta"]);

    fixture
        .workspace
        .project
        .get_mut(group_id)
        .unwrap()
        .children
        .swap(0, 1);
    fixture.draw(vec![], false);
    assert!(style_selection::selected_parts(&fixture.context).is_empty());
    assert_eq!(copy_from_menu(&mut fixture), ["Alpha"]);
}
