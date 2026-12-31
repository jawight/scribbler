use super::*;
use crate::egui::{Context, Shape};

fn fixture() -> (Workspace, [Uuid; 3]) {
    let mut workspace = Workspace::blank();
    let mut chapter = Item::new("Chapter", Kind::Folder);
    let mut child = Item::new("Child", Kind::Text);
    let mut grandchild = Item::new("Grandchild", Kind::Text);
    child.text = "one two six".into();
    grandchild.text = "a bb ccc".into();
    let ids = [chapter.id, child.id, grandchild.id];
    grandchild.included = true;
    child.children.push(grandchild);
    child.included = true;
    chapter.children.push(child);
    chapter.included = true;
    workspace.project.items[0].children = vec![chapter];
    (workspace, ids)
}

fn set(project: &mut Project, id: Uuid, goal: u64, unit: DocumentTargetUnit, rest: DocumentTarget) {
    project
        .targets
        .get_or_insert_with(Default::default)
        .set_document_target(id, DocumentTarget { goal, unit, ..rest });
}

fn outline(project: &Project, id: Uuid, compile_only: bool) -> Total {
    outline_total(project, project.get(id).unwrap(), compile_only)
}

#[test]
fn gdt_t02_recursive_progress_and_compile_inclusion() {
    use DocumentTargetUnit::Words;
    let (mut workspace, [chapter, child, grandchild]) = fixture();
    set(
        &mut workspace.project,
        chapter,
        12,
        Words,
        DocumentTarget::default(),
    );
    set(
        &mut workspace.project,
        child,
        6,
        Words,
        DocumentTarget::default(),
    );

    let render = |work: &mut Workspace| {
        let draft = work.project.items[0].id;
        let output = Context::default().run_ui(Default::default(), |ui| {
            work.board.draw(
                ui,
                &mut work.project,
                draft,
                false,
                false,
                &mut work.preferences.group_filter_defaults,
            );
        });
        output
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let labels = render(&mut workspace);
    for expected in [
        "Target",
        "Target Unit",
        "Progress",
        "Total Target",
        "Total Progress",
        "0%",
        "18 words",
        "33%",
    ] {
        assert!(labels.iter().any(|label| label == expected), "{expected}");
    }
    let project = &mut workspace.project;
    let total = outline(project, child, false);
    assert_eq!((total.goal, total.count), (6, 6));
    let total = outline(project, chapter, false);
    assert_eq!((total.goal, total.count), (18, 6));

    project.get_mut(child).unwrap().included = false;
    project.group_views.outline_columns.compile_only_totals = true;
    let included: Vec<_> = Workspace::compile_descendants(project.get(chapter).unwrap())
        .filter(|item| item.included)
        .map(|item| item.id)
        .collect();
    assert_eq!(included, [grandchild]);
    let total = outline(project, chapter, true);
    assert_eq!((total.goal, total.count), (12, 3));
    set(project, grandchild, 4, Words, DocumentTarget::default());
    project.get_mut(grandchild).unwrap().included = false;
    let leaf = outline(project, grandchild, true);
    assert_eq!((leaf.goal, leaf.count), (4, 3));
    set(project, grandchild, 0, Words, DocumentTarget::default());
    project.get_mut(grandchild).unwrap().included = true;

    project.get_mut(chapter).unwrap().included = false;
    assert_eq!(outline(project, chapter, true).goal, 0);
    project.group_views.outline_columns.compile_only_totals = false;
    project.get_mut(grandchild).unwrap().text = "word ".repeat(22);
    let labels = render(&mut workspace);
    assert!(labels.iter().any(|label| label == "100%"));
    let mut settings = target(&workspace.project, chapter);
    settings.show_overrun = true;
    set(&mut workspace.project, chapter, 12, Words, settings);
    let labels = render(&mut workspace);
    assert!(labels.iter().any(|label| label == "139%"));
}

#[test]
fn gdt_t03_mixed_unit_election_and_per_item_truncation() {
    use DocumentTargetUnit::{Characters, Words};
    let (mut workspace, [chapter, child, grandchild]) = fixture();
    let project = &mut workspace.project;
    let defaults = DocumentTarget::default();
    set(project, chapter, 9, Words, defaults);
    set(project, child, 17, Characters, defaults);
    let tie = outline(project, chapter, false);
    assert_eq!((tie.goal, tie.unit, tie.count), (11, Words, 6));
    set(project, grandchild, 5, Characters, defaults);
    let characters = outline(project, chapter, false);
    assert_eq!(
        (characters.goal, characters.unit, characters.count),
        (76, Characters, 19)
    );

    let extra = Item::new("Fourth", Kind::Text);
    let extra_id = extra.id;
    let zero = Item::new("Zero", Kind::Text);
    let zero_id = zero.id;
    project
        .get_mut(chapter)
        .unwrap()
        .children
        .extend([extra, zero]);
    set(project, child, 5, Characters, defaults);
    set(project, extra_id, 9, Words, defaults);
    let tie = outline(project, chapter, false);
    assert_eq!((tie.goal, tie.unit), (18, Words));
    set(project, zero_id, 0, Characters, defaults);
    let zero = outline(project, chapter, false);
    assert_eq!((zero.goal, zero.unit), (18, Words));
    for id in [chapter, extra_id] {
        set(project, id, u64::MAX, Words, defaults);
    }
    assert_eq!(
        outline(project, chapter, false).goal,
        2 * u128::from(u64::MAX)
    );
}

#[test]
fn gdt_t04_scrivenings_membership_and_additive_thresholds() {
    use DocumentTargetUnit::{Characters, Words};
    let (mut workspace, [chapter, first, second]) = fixture();
    let project = &mut workspace.project;
    let second_item = project.get_mut(first).unwrap().children.pop().unwrap();
    project.get_mut(chapter).unwrap().children.push(second_item);
    let settings = |minimum, allowance, notify| DocumentTarget {
        minimum,
        allowance,
        notify,
        show_allowance: true,
        ..Default::default()
    };
    set(project, chapter, 12, Words, settings(8, 4, false));
    set(project, first, 0, Words, settings(0, 0, true));
    set(project, second, 0, Words, settings(0, 0, false));
    let group = scrivenings::sections(project.get(chapter).unwrap(), true);
    let total = session_total(project, &group, Some(chapter));
    assert_eq!(
        (total.count, total.goal, total.minimum, total.allowance),
        (6, 12, 8, 4)
    );

    set(project, first, 6, Words, settings(4, 2, true));
    let total = session_total(project, &group, Some(chapter));
    assert_eq!(
        (total.count, total.goal, total.minimum, total.allowance),
        (6, 18, 12, 6)
    );
    let children = [first, second].map(|id| scrivenings::Section { id, depth: 0 });
    for (selection, notify) in [(first, true), (second, false)] {
        let total = session_total(project, &children, Some(selection));
        assert_eq!(
            (
                total.count,
                total.goal,
                total.minimum,
                total.allowance,
                total.notify
            ),
            (6, 6, 4, 2, notify)
        );
    }

    let zero = session_total(project, &children[1..], Some(second));
    let ctx = Context::default();
    let output = ctx.run_ui(Default::default(), |ui| zero.draw(ui));
    assert!(output.shapes.is_empty());
    set(project, first, 17, Characters, settings(12, 7, true));
    set(project, second, 5, Characters, settings(5, 3, false));
    let total = session_total(project, &group, Some(chapter));
    assert_eq!(
        (
            total.unit,
            total.goal,
            total.minimum,
            total.allowance,
            total.count
        ),
        (Characters, 94, 65, 34, 19)
    );
    let total = session_total(project, &group[..2], Some(chapter));
    assert_eq!(
        (
            total.unit,
            total.goal,
            total.minimum,
            total.allowance,
            total.count
        ),
        (Words, 14, 10, 5, 3)
    );

    workspace.selected = Some(chapter);
    workspace.continuous[0] = true;
    let output = ctx.run_ui(Default::default(), |ui| {
        workspace.editor(ui, false);
    });
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
        Shape::Text(text) if text.galley.text() == "(19) / 94 characters")));
}
