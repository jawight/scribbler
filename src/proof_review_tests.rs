use super::*;
use scribbler::organization::ReferenceTarget;
use std::fs;

fn proof_workspace() -> (Workspace, [Uuid; 2], Uuid) {
    let mut workspace = Workspace::blank();
    let first = workspace.selected.unwrap();
    let mut second = Item::new("Second", Kind::Text);
    let second_id = second.id;
    second.text = "Café second proof body".into();
    workspace.project.add_after(second, first).unwrap();
    workspace.project.get_mut(first).unwrap().text = "First proof body".into();
    let research = workspace
        .project
        .items
        .iter()
        .find(|item| item.kind == Kind::Research)
        .unwrap()
        .id;
    workspace.compile_settings.format = CompileFormat::PlainText;
    workspace
        .compile_settings
        .section_layouts
        .extend([first, second_id].map(|id| (id, SectionLayout::Text)));
    (workspace, [first, second_id], research)
}

fn marker(id: Uuid) -> String {
    format!("<ID:{:X}>", id.hyphenated())
}

fn proof_path(filename: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("scribbler-proof-{}", Uuid::new_v4()));
    fs::create_dir(&dir).unwrap();
    dir.join(filename)
}

fn enable_proof(settings: &mut CompileSettings) {
    settings.plain_text_section_references = true;
    settings.plain_text_identifiers_only = true;
}

#[test]
fn ppr_t01_compile_identifiers_only() {
    let (mut workspace, ids, _) = proof_workspace();
    let settings = &mut workspace.compile_settings;
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
        assert!(!plain_text_reference_options(ui, settings).enabled());
    });
    enable_proof(settings);
    let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
        assert!(plain_text_reference_options(ui, settings).enabled());
    });
    let path = proof_path("Compile.txt");
    workspace.compile_to(&ids, &path).unwrap();
    let expected = format!(
        "{}\nFirst proof body\n\n{}\nCafé second proof body",
        marker(ids[0]),
        marker(ids[1]),
    );
    assert_eq!(fs::read(&path).unwrap(), expected.as_bytes());
    workspace.compile_settings.plain_text_section_references = false;
    workspace.compile_to(&ids, &path).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "First proof body\n\nCafé second proof body"
    );
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn ppr_export_keeps_identities_when_a_section_has_no_rendered_content() {
    let (mut workspace, ids, _) = proof_workspace();
    let mut suppressed = Item::new("No synopsis", Kind::Text);
    suppressed.text = "Unrendered body".into();
    let suppressed_id = suppressed.id;
    workspace.project.add_after(suppressed, ids[0]).unwrap();
    workspace
        .compile_settings
        .section_layouts
        .insert(suppressed_id, SectionLayout::Synopsis);
    enable_proof(&mut workspace.compile_settings);
    let path = proof_path("Suppressed.txt");
    workspace
        .compile_to(&[ids[0], suppressed_id, ids[1]], &path)
        .unwrap();
    let output = fs::read_to_string(&path).unwrap();
    assert_eq!(
        output
            .lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        [
            marker(ids[0]),
            "First proof body".into(),
            marker(ids[1]),
            "Café second proof body".into()
        ],
    );
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

fn click_body_line(
    workspace: &mut Workspace,
    proof: Uuid,
    text: &str,
    line_index: usize,
    secondary: bool,
) {
    let ctx = egui::Context::default();
    let mut draw = |events| {
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                workspace.edit_text_item(ui, proof, secondary);
            },
        )
    };
    let output = draw(Vec::new());
    let pos = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(shape) if shape.galley.text() == text => {
                let row = &shape.galley.rows[line_index];
                let glyph = &row.glyphs[2];
                Some(shape.pos + row.pos.to_vec2() + glyph.logical_rect().center().to_vec2())
            }
            _ => None,
        })
        .expect("proof body is visible");
    let pointer = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let _ = draw(vec![egui::Event::PointerMoved(pos), pointer(true)]);
    let _ = draw(vec![pointer(false)]);
}

#[test]
fn ppr_t02_import_and_follow_proof_link_in_split() {
    let (mut workspace, ids, research) = proof_workspace();
    let path = proof_path("Peer Review.txt");
    enable_proof(&mut workspace.compile_settings);
    workspace.compile_to(&ids, &path).unwrap();
    workspace.project.get_mut(ids[0]).unwrap().title = "Untitled Document".into();
    workspace.project.get_mut(ids[1]).unwrap().title = "A \"quoted\" title!".into();
    workspace.open_in_pane(Some(ids[0]), true);
    workspace.open_in_pane(Some(research), false);
    workspace.import_paths(std::slice::from_ref(&path));

    let proof = workspace.selected.unwrap();
    let item = &workspace.project.get(research).unwrap().children[0];
    assert_eq!(item.id, proof);
    assert_eq!(item.kind, Kind::Text);
    assert_eq!(item.title, "Peer Review");
    let expected = "[Open \"Untitled Document\"]\nFirst proof body\n\n[Open \"A \"quoted\" title!\"]\nCafé second proof body";
    assert_eq!(item.text, expected);
    let links = item.rich_text.as_ref().unwrap().links();
    assert_eq!(links.len(), 2);
    for (link, id) in links.iter().zip(ids) {
        let title = &workspace.project.get(id).unwrap().title;
        assert_eq!(
            &item.text[link.range.clone()],
            format!("[Open \"{title}\"]")
        );
        assert_eq!(link.target, ReferenceTarget::Item(id));
    }
    workspace.project =
        serde_json::from_slice(&serde_json::to_vec(&workspace.project).unwrap()).unwrap();
    click_body_line(&mut workspace, proof, expected, 3, false);
    assert_eq!(workspace.selected, Some(proof));
    assert_eq!(workspace.secondary, Some(ids[1]));
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn ppr_t03_import_repeated_and_unmatched_markers() {
    let (mut workspace, _, research) = proof_workspace();
    let target = Uuid::parse_str("abcdef01-abcd-abcd-abcd-abcdefabcdef").unwrap();
    let mut source = Item::new("Source", Kind::Text);
    source.id = target;
    workspace
        .project
        .add_relative(source, workspace.selected)
        .unwrap();
    let absent = marker(Uuid::new_v4());
    let lowercase = format!("<ID:{target}>");
    let uppercase = marker(target);
    let path = proof_path("Mixed.txt");
    fs::write(
        &path,
        format!("{absent}\nFirst\n{lowercase}\nSecond\n{uppercase}\nThird\n{uppercase}\nFourth"),
    )
    .unwrap();
    workspace.open_in_pane(Some(research), false);
    workspace.import_paths(std::slice::from_ref(&path));
    let proof = workspace.selected.unwrap();
    let research_folder = workspace.project.get(research).unwrap();
    assert_eq!(research_folder.children.len(), 1);
    let item = &research_folder.children[0];
    assert_eq!(item.id, proof);
    let expected = format!(
        "{absent}\nFirst\n{lowercase}\nSecond\n[Open \"Source\"]\nThird\n[Open \"Source\"]\nFourth"
    );
    assert_eq!(item.text, expected);
    let links = item.rich_text.as_ref().unwrap().links();
    assert_eq!(links.len(), 2);
    assert!(links[0].range.end < links[1].range.start);
    for link in links {
        assert_eq!(&item.text[link.range.clone()], "[Open \"Source\"]");
        assert_eq!(link.target, ReferenceTarget::Item(target));
    }
    for line_index in [4, 6] {
        workspace.open_in_pane(Some(proof), true);
        workspace.open_in_pane(Some(research), false);
        click_body_line(&mut workspace, proof, &expected, line_index, true);
        assert_eq!(workspace.selected, Some(target));
        assert_eq!(workspace.secondary, Some(proof));
        assert_eq!(workspace.detached_binder_selection, [proof]);
    }
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn ppr_ordinary_text_link_keeps_existing_pane_navigation() {
    let (mut workspace, [source, target], research) = proof_workspace();
    let body = "Ordinary link";
    let item = workspace.project.get_mut(source).unwrap();
    item.text = body.into();
    assert!(
        item.rich_text
            .get_or_insert_with(Default::default)
            .set_link(body, 0..body.len(), ReferenceTarget::Item(target),)
    );
    let serialized = serde_json::to_string(item).unwrap();
    assert!(!serialized.contains("proof_reference"));
    let loaded: Item = serde_json::from_str(&serialized).unwrap();
    let link = loaded.rich_text.unwrap().links()[0].clone();
    assert!(!link.proof_reference);

    workspace.open_in_pane(Some(research), true);
    click_body_line(&mut workspace, source, body, 0, false);
    assert_eq!(workspace.selected, Some(source));
    assert_eq!(workspace.secondary, Some(research));

    assert!(workspace.open_text_link(&egui::Context::default(), source, link, false));
    assert_eq!(workspace.selected, Some(target));
    assert_eq!(workspace.secondary, Some(research));
}
