use crate::Workspace;
use scribbler::{
    compile::{
        CompileFormat, SectionLayout, SectionSeparator, SectionSeparatorSet, SectionSeparators,
    },
    project::{Item, Kind},
};
use std::fs;

#[test]
fn css_t03_filtered_empty_title_only_and_existing_ancestor_control() {
    let mut workspace = Workspace::blank();
    let mut folder = Item::new("Scope title", Kind::Folder);
    let scope = folder.id;
    let text = |title: &str, body: &str| {
        let mut item = Item::new(title, Kind::Text);
        item.text = body.into();
        item
    };
    let first = text("First", "A");
    let empty = text("Empty", "");
    let mut filtered = text("Filtered", "FILTERED BODY");
    filtered.included = false;
    let title = text("Title only", "");
    let last = text("Last", "B");
    let kept = [first.id, title.id, last.id];
    let empty_and_filtered = [empty.id, filtered.id];
    folder.children = vec![first, filtered, empty, title, last];
    workspace.project.items[0].children = vec![folder];

    let settings = &mut workspace.compile_settings;
    settings.format = CompileFormat::PlainText;
    settings.scope = Some(scope);
    settings.set_item_layout(kept[1], Some(SectionLayout::Title));
    for item in empty_and_filtered {
        settings.set_item_layout(item, Some(SectionLayout::TextAndNotes));
    }
    let mut separators = SectionSeparators::default();
    separators.text.before = SectionSeparator::Double;
    separators.layouts.insert(
        SectionLayout::TextAndNotes,
        SectionSeparatorSet {
            after: SectionSeparator::Custom("OMITTED OVERRIDE".into()),
            after_enabled: true,
            ..SectionSeparatorSet::default()
        },
    );
    settings.section_separators = Some(separators);

    let tmp = std::env::temp_dir().join(format!("scribbler-separators-{}.txt", scope));
    let compile = |workspace: &Workspace, selection: &[uuid::Uuid]| {
        workspace.compile_to(selection, &tmp).unwrap();
        let output = fs::read_to_string(&tmp).unwrap();
        fs::remove_file(&tmp).unwrap();
        output
    };
    let selection = workspace.default_compile_selection();
    assert!(selection.contains(&empty_and_filtered[0]));
    assert!(!selection.contains(&empty_and_filtered[1]));
    assert!(!selection.contains(&scope));
    assert_eq!(compile(&workspace, &selection), "A\n\nTitle only\n\nB");
    assert_eq!(compile(&workspace, &selection), compile(&workspace, &kept));

    workspace.compile_settings.include_scope_heading = true;
    let selection = workspace.default_compile_selection();
    assert!(selection.contains(&scope));
    assert_eq!(
        compile(&workspace, &selection),
        "Scope title\n\nA\n\nTitle only\n\nB"
    );
}
