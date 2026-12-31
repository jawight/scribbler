use super::*;
use scribbler::{
    organization::ReferenceTarget,
    project::Project,
    rich_text::{ParagraphAlignment, ParagraphFormat},
};

fn range(text: &str, label: &str) -> Range<usize> {
    let start = text.find(label).unwrap();
    start..start + label.len()
}

fn item(text: &str) -> Item {
    let mut item = Item::new("Manuscript", Kind::Text);
    item.text = text.to_owned();
    item.rich_text = Some(RichText::default());
    item
}

fn note(item: &mut Item, label: &str, kind: AnnotationKind, body: &str) -> Uuid {
    let at = range(&item.text, label);
    item.rich_text
        .as_mut()
        .unwrap()
        .add_annotation(&item.text, at, kind, body)
        .unwrap()
}

fn notes(item: &Item) -> &[Annotation] {
    item.rich_text.as_ref().unwrap().annotations()
}

fn convert(item: &mut Item, direction: Direction, punctuation: bool) -> bool {
    convert_item(
        item,
        direction,
        0..item.text.len(),
        &mut (0..0),
        &ConversionOptions {
            author: "Ada Writer",
            include_punctuation: punctuation,
            footnote_marker: None,
        },
    )
}

#[test]
fn ac_t01_caret_moves_trimmed_formatted_body_and_preserves_footnotes() {
    for (text, expected) in [
        ("Before [body] After Footnote", "After"),
        ("[body] After Footnote", "After"),
        ("Footnote Before [body]", "Before"),
    ] {
        let text = text.replace("[body]", "  bold italic  ");
        let mut item = item(&text);
        let footnote = note(
            &mut item,
            "Footnote",
            AnnotationKind::Footnote,
            "original footnote",
        );
        let source = note(
            &mut item,
            "  bold italic  ",
            AnnotationKind::InlineAnnotation,
            "",
        );
        let rich = item.rich_text.as_mut().unwrap();
        rich.annotation_mut(source).unwrap().color = Some(TextColor {
            alpha: 31,
            ..TextColor::rgb(0, 102, 0)
        });
        rich.apply(&text, range(&text, "bold"), FormatChange::Bold(true));
        rich.apply(&text, range(&text, "italic"), FormatChange::Italic(true));
        rich.set_link(
            &text,
            range(&text, "italic"),
            ReferenceTarget::Item(item.id),
        );
        rich.apply_paragraph_style(
            0,
            ParagraphFormat {
                alignment: ParagraphAlignment::Center,
                ..Default::default()
            },
        );
        assert!(convert(&mut item, Direction::InspectorComment, false));
        assert!(!item.text.contains("bold italic"));
        let comment = notes(&item)
            .iter()
            .find(|n| n.kind == AnnotationKind::Comment)
            .unwrap();
        assert_ne!(comment.id, source);
        assert_eq!(&item.text[comment.range.clone()], expected);
        assert_eq!(comment.body, "bold italic");
        assert_eq!(comment.color, Some(TextColor::rgb(199, 255, 199)));
        let details = comment.comment_details.as_ref().unwrap();
        assert_eq!(details.author, "Ada Writer");
        assert_eq!(details.emphasis[0].range, 0..4);
        assert!(details.emphasis[0].format.bold);
        assert_eq!(details.emphasis[1].range, 5..11);
        assert!(details.emphasis[1].format.italic);
        assert!(item.rich_text.as_ref().unwrap().links().is_empty());
        assert!(notes(&item).iter().any(|n| n.id == footnote
            && n.body == "original footnote"
            && &item.text[n.range.clone()] == "Footnote"));
    }
}

#[test]
fn ac_t02_placeholder_round_trip_and_punctuation_eligibility() {
    let mut doc = item("Everything");
    note(&mut doc, "Everything", AnnotationKind::InlineAnnotation, "");
    assert!(convert(&mut doc, Direction::InspectorComment, false));
    assert_eq!(doc.text, PLACEHOLDER);
    assert_eq!(notes(&doc)[0].range, 0..PLACEHOLDER.len());
    assert_eq!(notes(&doc)[0].body, "Everything");
    assert!(convert(&mut doc, Direction::InlineAnnotation, false));
    assert_eq!(doc.text, "(Linked Comment) Everything");
    assert_eq!(&doc.text[notes(&doc)[0].range.clone()], " Everything");

    for punctuation in [false, true] {
        let mut doc = item("! Only body Anchored");
        let footnote = note(&mut doc, "Anchored", AnnotationKind::Footnote, "keep");
        note(&mut doc, "Only body", AnnotationKind::InlineAnnotation, "");
        assert!(convert(&mut doc, Direction::InspectorComment, punctuation));
        let comment = notes(&doc)
            .iter()
            .find(|n| n.kind == AnnotationKind::Comment)
            .unwrap();
        assert_eq!(
            &doc.text[comment.range.clone()],
            if punctuation { "!" } else { PLACEHOLDER }
        );
        assert!(
            notes(&doc)
                .iter()
                .any(|n| n.id == footnote && &doc.text[n.range.clone()] == "Anchored")
        );
    }
}

#[test]
fn ac_t03_reverse_keeps_anchors_skips_footnotes_and_missing_bodies() {
    let mut doc = item("One two aside Empty Missing");
    let original = note(&mut doc, "One", AnnotationKind::Comment, "text");
    doc.rich_text
        .as_mut()
        .unwrap()
        .annotation_mut(original)
        .unwrap()
        .color = Some(TextColor::rgb(255, 128, 128));
    let footnote = note(&mut doc, "two", AnnotationKind::Footnote, "foot");
    let existing = note(&mut doc, "aside", AnnotationKind::InlineAnnotation, "");
    let empty = note(&mut doc, "Empty", AnnotationKind::Comment, "");
    let missing = note(&mut doc, "Missing", AnnotationKind::Comment, "");
    let mut encoded = serde_json::to_value(doc.rich_text.as_ref().unwrap()).unwrap();
    encoded["annotations"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|row| row["id"] == missing.to_string())
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("body");
    doc.rich_text = Some(serde_json::from_value(encoded).unwrap());
    assert!(convert(&mut doc, Direction::InlineAnnotation, false));
    assert_eq!(doc.text, "One text two aside Empty  Missing");
    assert!(
        notes(&doc)
            .iter()
            .all(|n| n.id != original && n.id != empty)
    );
    assert!(
        notes(&doc)
            .iter()
            .any(|n| n.id == footnote && &doc.text[n.range.clone()] == "two")
    );
    assert!(
        notes(&doc)
            .iter()
            .any(|n| n.id == existing && &doc.text[n.range.clone()] == "aside")
    );
    assert!(
        notes(&doc)
            .iter()
            .any(|n| n.id == missing && n.body_missing)
    );
    let inserted = notes(&doc)
        .iter()
        .find(|n| &doc.text[n.range.clone()] == " text")
        .unwrap();
    assert_eq!(inserted.color, Some(TextColor::rgb(153, 0, 0)));
    assert!(
        notes(&doc).iter().any(
            |n| &doc.text[n.range.clone()] == " " && n.kind == AnnotationKind::InlineAnnotation
        )
    );
}

fn workspace_pair(direction: Direction) -> (Workspace, [Uuid; 2]) {
    let mut workspace = Workspace::blank();
    let parent = workspace.project.items[0].id;
    let mut docs = [
        item("Start first End earlier"),
        item("Start second End later"),
    ];
    let (kind, _) = direction.kinds();
    note(&mut docs[0], "first", kind, "first body");
    note(&mut docs[0], "earlier", kind, "outside");
    note(&mut docs[1], "second", kind, "second body");
    note(&mut docs[1], "later", kind, "outside");
    let ids = docs.each_ref().map(|doc| doc.id);
    for doc in docs {
        assert!(workspace.project.insert(doc, parent, None));
    }
    (workspace, ids)
}

#[test]
fn ac_t04_fc_04_combined_scopes_and_clipped_notes_stay_within_documents() {
    for direction in [
        Direction::InspectorComment,
        Direction::InlineAnnotation,
        Direction::InspectorFootnote,
        Direction::InlineFootnote,
    ] {
        for scenario in ["caret", "local", "spanning", "clipped", "leading"] {
            let (mut workspace, ids) = workspace_pair(direction);
            let body = scrivenings::body_id(ids[0], false);
            let ctx = egui::Context::default();
            let _ = ctx.run_ui(Default::default(), |ui| {
                let text = workspace.project.get(ids[0]).unwrap().text.clone();
                let local = match scenario {
                    "local" => 0..15,
                    "clipped" => 8..15,
                    "leading" => range(&text, "first"),
                    _ => 0..0,
                };
                crate::find_view::select_editor(ui.ctx(), body, &text, local);
                let selection =
                    (scenario == "spanning").then_some(scrivenings::ConversionSelection {
                        start: (ids[0], 12),
                        end: (ids[1], 17),
                    });
                let scopes = workspace.annotation_scopes(ui, ids[0], body, &ids, selection);
                let changed = workspace.convert_annotations(ui, (ids[0], body), scopes, direction);
                let clips_into_footnote = matches!(direction, Direction::InspectorFootnote);
                assert_eq!(changed, scenario != "clipped" || clips_into_footnote);
                let expected_sources = match scenario {
                    "caret" => [0, 0],
                    "clipped" if clips_into_footnote => [1, 2],
                    "local" | "leading" => [1, 2],
                    "spanning" => [1, 1],
                    _ => [2, 2],
                };
                for (id, expected) in ids.into_iter().zip(expected_sources) {
                    let doc = workspace.project.get(id).unwrap();
                    assert_eq!(
                        notes(doc)
                            .iter()
                            .filter(|note| direction.accepts(note))
                            .count(),
                        expected
                    );
                    assert!(
                        notes(doc)
                            .iter()
                            .all(|note| doc.text.get(note.range.clone()).is_some())
                    );
                }
            });
        }
    }
}

#[test]
fn ac_t05_no_eligible_or_refused_edit_leaves_selection_and_history() {
    let (mut workspace, ids) = workspace_pair(Direction::InlineAnnotation);
    let body = scrivenings::body_id(ids[0], false);
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        let doc = workspace.project.get(ids[0]).unwrap().clone();
        crate::find_view::select_editor(ui.ctx(), body, &doc.text, 2..4);
        let scope = || {
            vec![Scope {
                document: ids[0],
                body,
                range: 0..doc.text.len(),
            }]
        };
        assert!(!workspace.convert_annotations(
            ui,
            (ids[0], body),
            scope(),
            Direction::InspectorComment
        ));
        ui.add_enabled_ui(false, |ui| {
            assert!(!workspace.convert_annotations(
                ui,
                (ids[0], body),
                scope(),
                Direction::InlineAnnotation
            ));
        });
        assert_eq!(workspace.project.get(ids[0]).unwrap(), &doc);
        assert_eq!(
            rich_view::selected_bytes(ui.ctx(), body, &doc.text),
            Some(2..4)
        );
        assert!(!workspace.shared_text_history.contains(ids[0]));
        assert!(!convert(
            &mut item("No notes"),
            Direction::InspectorComment,
            false
        ));
        assert!(!convert(
            &mut item("No notes"),
            Direction::InlineAnnotation,
            false
        ));
    });
}

#[test]
fn ac_t06_fc_05_colors_grouped_undo_redo_and_reopen() {
    assert_eq!(
        Direction::InspectorComment.color(Some(TextColor::rgb(102, 0, 0))),
        TextColor::rgb(255, 199, 199)
    );
    assert_eq!(
        Direction::InspectorComment.color(Some(TextColor::rgb(0, 0, 255))),
        TextColor::rgb(240, 240, 255)
    );
    assert_eq!(
        Direction::InlineAnnotation.color(None),
        TextColor::rgb(255, 0, 0)
    );
    for direction in [
        Direction::InspectorComment,
        Direction::InlineAnnotation,
        Direction::InspectorFootnote,
        Direction::InlineFootnote,
    ] {
        let (mut workspace, ids) = workspace_pair(direction);
        workspace.project.footnote_marker.enabled = true;
        workspace.project.footnote_marker.text = "†".to_owned();
        let body = scrivenings::body_id(ids[0], false);
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(Default::default(), |ui| {
            let manuscript = |project: &Project| {
                ids.map(|id| {
                    let doc = project.get(id).unwrap();
                    (doc.text.clone(), doc.rich_text.clone())
                })
            };
            let original = manuscript(&workspace.project);
            crate::find_view::select_editor(ui.ctx(), body, &original[0].0, 0..0);
            let scopes = workspace.annotation_scopes(ui, ids[0], body, &ids, None);
            assert!(workspace.convert_annotations(ui, (ids[0], body), scopes, direction));
            let after = manuscript(&workspace.project);
            assert_ne!(original, after);
            assert_eq!(
                workspace
                    .shared_text_history
                    .action(workspace.project.get(ids[0]).unwrap(), false),
                Some(direction.action())
            );
            assert!(workspace.shared_text_history.replay_group(
                ui,
                &mut workspace.project,
                ids[0],
                false
            ));
            assert_eq!(manuscript(&workspace.project), original);
            assert!(workspace.shared_text_history.replay_group(
                ui,
                &mut workspace.project,
                ids[0],
                true
            ));
            assert_eq!(manuscript(&workspace.project), after);
            assert!(ui.memory(|memory| memory.has_focus(body)));
            assert_eq!(
                rich_view::cursor_bytes(ui.ctx(), body, &after[0].0),
                Some(0..0)
            );
            let path = std::env::current_dir()
                .unwrap()
                .join(format!("annotation-{}.scbr", Uuid::new_v4()));
            workspace.project.write_new(&path).unwrap();
            let reopened = Project::read(&path).unwrap();
            std::fs::remove_file(path).unwrap();
            assert_eq!(manuscript(&reopened), after);
            assert_eq!(reopened.footnote_marker, workspace.project.footnote_marker);
        });
    }
}

#[test]
fn ac_t04_repeat_conversion_clears_spanning_selection_after_success() {
    let (mut workspace, ids) = workspace_pair(Direction::InlineAnnotation);
    let sections = ids.map(|id| scrivenings::Section { id, depth: 0 });
    let bodies = ids.map(|id| scrivenings::body_id(id, false));
    workspace.formatting_editors.previous_continuous[0] = ids.to_vec();
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        let first = &workspace.project.get(ids[0]).unwrap().text;
        crate::find_view::select_editor(ui.ctx(), bodies[0], first, first.len()..first.len());
        workspace.scrivenings_sessions[0].current = Some(ids[0]);
    });
    let _ = ctx.run_ui(
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::ArrowRight,
                physical_key: None,
                modifiers: egui::Modifiers::SHIFT,
                pressed: true,
                repeat: false,
            }],
            ..Default::default()
        },
        |ui| {
            workspace.scrivenings_sessions[0].navigate(ui, &sections, &workspace.project, false);
            assert!(ui.memory(|memory| memory.has_focus(bodies[1])));
            let second = &workspace.project.get(ids[1]).unwrap().text;
            crate::find_view::select_editor(ui.ctx(), bodies[1], second, 0..17);
            assert!(!workspace.convert_active_annotations(
                ui,
                ids[1],
                bodies[1],
                Direction::InspectorComment
            ));
            assert!(
                workspace.scrivenings_sessions[0]
                    .conversion_selection(ui.ctx(), &ids, false)
                    .is_some()
            );
            assert!(workspace.convert_active_annotations(
                ui,
                ids[1],
                bodies[1],
                Direction::InlineAnnotation
            ));
            assert!(
                workspace.scrivenings_sessions[0]
                    .conversion_selection(ui.ctx(), &ids, false)
                    .is_none()
            );
            assert!(ui.memory(|memory| memory.has_focus(bodies[1])));
            let second = &workspace.project.get(ids[1]).unwrap().text;
            assert_eq!(
                rich_view::selected_bytes(ui.ctx(), bodies[1], second),
                Some(0..29)
            );
            assert!(!workspace.convert_active_annotations(
                ui,
                ids[1],
                bodies[1],
                Direction::InlineAnnotation
            ));
            let first = workspace.project.get(ids[0]).unwrap();
            let second = workspace.project.get(ids[1]).unwrap();
            assert_eq!(first.text, "Start first End earlier");
            assert_eq!(second.text, "Start second second body End later");
            assert_eq!(
                notes(second)
                    .iter()
                    .filter(|note| note.kind == AnnotationKind::Comment)
                    .count(),
                1
            );
        },
    );
}

#[test]
fn sln_t05_native_comments_convert_with_emphasis_and_keep_numbered_footnotes() {
    let mut project = Project::new("Linked notes");
    let document = &mut project.items[0].children[0];
    document.text = "Anchor! Footnote".into();
    document.rich_text = Some(RichText::default());
    let comment = note(
        document,
        "Anchor!",
        AnnotationKind::Comment,
        "émphasis\nNext",
    );
    let footnote = note(
        document,
        "Footnote",
        AnnotationKind::Footnote,
        "Footnote body",
    );
    let rich = document.rich_text.as_mut().unwrap();
    let comment = rich.annotation_mut(comment).unwrap();
    comment.color = Some(TextColor::rgb(199, 255, 199));
    comment.comment_details = Some(CommentDetails {
        author: "Ada".into(),
        emphasis: vec![FormatSpan {
            range: 0..9,
            format: CharacterFormat {
                italic: true,
                ..Default::default()
            },
        }],
    });
    rich.annotation_mut(footnote).unwrap().footnote_number = Some(7);
    let id = document.id;

    assert!(convert(document, Direction::InlineAnnotation, false));
    let path = std::env::current_dir()
        .unwrap()
        .join(format!("linked-note-{}.scbr", Uuid::new_v4()));
    project.write_new(&path).unwrap();
    let reopened = Project::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();

    let converted = reopened.get(id).unwrap();
    assert_eq!(converted.text, "Anchor! émphasis\nNext Footnote");
    let rich = converted.rich_text.as_ref().unwrap();
    assert!(!rich.format_at(7).italic);
    assert!(rich.format_at(8).italic);
    let linked = notes(converted)
        .iter()
        .find(|note| note.id == footnote)
        .unwrap();
    assert_eq!(linked.kind, AnnotationKind::Footnote);
    assert_eq!(linked.footnote_number, Some(7));
    assert_eq!(&converted.text[linked.range.clone()], "Footnote");
    let inline = notes(converted)
        .iter()
        .find(|note| note.kind == AnnotationKind::InlineAnnotation)
        .unwrap();
    assert_eq!(&converted.text[inline.range.clone()], " émphasis\nNext");
    assert!(inline.color.is_some());
    assert_eq!(notes(converted).len(), 2);
}

fn convert_footnotes(
    item: &mut Item,
    direction: Direction,
    marker: Option<&str>,
    selection: Option<Range<usize>>,
) -> bool {
    let scope = selection.unwrap_or(0..item.text.len());
    let mut cursor = scope.clone();
    convert_item(
        item,
        direction,
        scope,
        &mut cursor,
        &ConversionOptions {
            author: "",
            include_punctuation: false,
            footnote_marker: marker,
        },
    )
}

#[test]
fn fc_01_marker_replaces_inline_span_and_body_keeps_only_emphasis() {
    let mut doc = item("Avant   café étiré  après aside comment");
    let source = note(
        &mut doc,
        "  café étiré  ",
        AnnotationKind::InlineFootnote,
        "",
    );
    let aside = note(&mut doc, "aside", AnnotationKind::InlineAnnotation, "");
    let comment = note(&mut doc, "comment", AnnotationKind::Comment, "keep");
    let rich = doc.rich_text.as_mut().unwrap();
    rich.apply(
        &doc.text,
        range(&doc.text, "café"),
        FormatChange::Set(CharacterFormat {
            bold: true,
            foreground: Some(TextColor::rgb(255, 0, 0)),
            named_style: Some(Uuid::new_v4()),
            ..Default::default()
        }),
    );
    rich.apply(
        &doc.text,
        range(&doc.text, "étiré"),
        FormatChange::Italic(true),
    );
    rich.set_link(
        &doc.text,
        range(&doc.text, "étiré"),
        ReferenceTarget::Item(doc.id),
    );
    rich.apply_paragraph_style(
        0,
        ParagraphFormat {
            alignment: ParagraphAlignment::Center,
            ..Default::default()
        },
    );

    assert!(convert_footnotes(
        &mut doc,
        Direction::InspectorFootnote,
        Some("†"),
        None
    ));
    assert_eq!(doc.text, "Avant †après aside comment");
    let rich = doc.rich_text.as_ref().unwrap();
    assert!(rich.links().is_empty());
    assert_eq!(
        rich.paragraph_styles()[0].format.alignment,
        ParagraphAlignment::Center
    );
    assert!(notes(&doc).iter().all(|note| note.id != source));
    for (id, anchor, body) in [(aside, "aside", ""), (comment, "comment", "keep")] {
        let note = notes(&doc).iter().find(|note| note.id == id).unwrap();
        assert_eq!(&doc.text[note.range.clone()], anchor);
        assert_eq!(note.body, body);
    }
    let linked = notes(&doc)
        .iter()
        .find(|note| note.kind == AnnotationKind::Footnote)
        .unwrap();
    assert_eq!(&doc.text[linked.range.clone()], "†");
    assert_eq!(linked.body, "café étiré");
    let emphasis = &linked.comment_details.as_ref().unwrap().emphasis;
    assert_eq!(
        emphasis,
        &[
            FormatSpan {
                range: range(&linked.body, "café"),
                format: CharacterFormat {
                    bold: true,
                    ..Default::default()
                }
            },
            FormatSpan {
                range: range(&linked.body, "étiré"),
                format: CharacterFormat {
                    italic: true,
                    ..Default::default()
                }
            }
        ]
    );
}

#[test]
fn fc_02_default_anchor_placeholder_and_clipped_selection() {
    for (text, selection, expected) in [
        ("Préface body", None, "Préface"),
        ("Préface body", Some(10..13), "Préface"),
        ("body", None, FOOTNOTE_PLACEHOLDER),
        ("Comment body", None, FOOTNOTE_PLACEHOLDER),
    ] {
        let mut doc = item(text);
        if text.starts_with("Comment") {
            note(&mut doc, "Comment", AnnotationKind::Comment, "keep");
        }
        note(&mut doc, "body", AnnotationKind::InlineFootnote, "");
        assert!(convert_footnotes(
            &mut doc,
            Direction::InspectorFootnote,
            None,
            selection
        ));
        let linked = notes(&doc)
            .iter()
            .find(|note| note.kind == AnnotationKind::Footnote)
            .unwrap();
        assert_eq!(&doc.text[linked.range.clone()], expected);
        assert_eq!(linked.body, "body");
    }

    let mut doc = item("Before note after");
    note(&mut doc, "note", AnnotationKind::InlineFootnote, "");
    let original = doc.clone();
    assert!(!convert_footnotes(
        &mut doc,
        Direction::InspectorFootnote,
        None,
        Some(0..9)
    ));
    assert_eq!(doc, original);
}

#[test]
fn fc_03_reverse_marker_matches_entire_anchor_and_skips_missing_body() {
    let mut doc = item("Ordinary † ‡ †‡ Empty Missing Comment");
    let mut ids = Vec::new();
    for (start, anchor, body) in [
        (0, "Ordinary", "café"),
        (9, "†", "current"),
        (13, "‡", "different"),
        (17, "†‡", "similar"),
        (24, "Empty", ""),
        (30, "Missing", ""),
    ] {
        let range = start..start + anchor.len();
        assert_eq!(&doc.text[range.clone()], anchor);
        let rich = doc.rich_text.as_mut().unwrap();
        ids.push(
            rich.add_annotation(&doc.text, range, AnnotationKind::Footnote, body)
                .unwrap(),
        );
    }
    let comment = note(&mut doc, "Comment", AnnotationKind::Comment, "keep");
    let rich = doc.rich_text.as_mut().unwrap();
    rich.annotation_mut(ids[0]).unwrap().comment_details = Some(CommentDetails {
        author: String::new(),
        emphasis: vec![FormatSpan {
            range: 0.."café".len(),
            format: CharacterFormat {
                underline: true,
                ..Default::default()
            },
        }],
    });
    rich.annotation_mut(ids[5]).unwrap().body_missing = true;
    assert!(convert_footnotes(
        &mut doc,
        Direction::InlineFootnote,
        Some("†"),
        None
    ));
    assert_eq!(
        doc.text,
        "Ordinary café  current ‡ different †‡ similar Empty  Missing Comment"
    );
    let inline: Vec<_> = notes(&doc)
        .iter()
        .filter(|note| note.kind == AnnotationKind::InlineFootnote)
        .map(|note| &doc.text[note.range.clone()])
        .collect();
    assert_eq!(inline, [" ", " similar", " different", " current", " café"]);
    assert_eq!(
        doc.rich_text.as_ref().unwrap().spans(),
        &[FormatSpan {
            range: range(&doc.text, "café"),
            format: CharacterFormat {
                underline: true,
                ..Default::default()
            }
        }]
    );
    for id in [ids[5], comment] {
        assert!(notes(&doc).iter().any(|note| note.id == id));
    }
}

#[test]
fn footnote_marker_default_and_configured_values_round_trip() {
    let mut project = Project::new("Footnotes");
    let old_data = serde_json::to_value(&project).unwrap();
    assert!(old_data.get("footnote_marker").is_none());
    let reopened: Project = serde_json::from_value(old_data).unwrap();
    assert_eq!(reopened.footnote_marker.text, "*");
    assert_eq!(reopened.footnote_marker.active_text(), None);

    project.footnote_marker.text = "†".to_owned();
    let data = serde_json::to_value(&project).unwrap();
    let mut reopened: Project = serde_json::from_value(data).unwrap();
    assert_eq!(reopened.footnote_marker.text, "†");
    assert_eq!(reopened.footnote_marker.active_text(), None);
    reopened.footnote_marker.enabled = true;
    assert_eq!(reopened.footnote_marker.active_text(), Some("†"));
    for invalid in ["", "†\r", "†\n"] {
        reopened.footnote_marker.text = invalid.to_owned();
        assert_eq!(reopened.footnote_marker.active_text(), None);
    }
}

#[test]
fn footnote_conversion_targets_focused_manuscript_with_no_history() {
    let (mut workspace, ids) = workspace_pair(Direction::InspectorFootnote);
    let body = scrivenings::body_id(ids[0], true);
    workspace.completion.track_editor(ids[0], body);
    workspace.formatting_editors.previous_continuous[1] = ids.to_vec();
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        ui.memory_mut(|memory| memory.request_focus(body));
        assert!(!workspace.shared_text_history.contains(ids[0]));
        let (document, editor) = workspace.annotation_transformation_target(ui).unwrap();
        assert_eq!((document, editor), (ids[0], body));
        assert!(workspace.convert_active_annotations(
            ui,
            document,
            editor,
            Direction::InspectorFootnote
        ));
        for id in ids {
            assert!(
                notes(workspace.project.get(id).unwrap())
                    .iter()
                    .all(|note| note.kind == AnnotationKind::Footnote)
            );
        }
    });
}

fn mark_inline_footnotes(doc: &mut Item, spans: &[&str]) {
    let rich = doc.rich_text.as_mut().unwrap();
    let mut end = 0;
    for span in spans {
        let start = end + doc.text[end..].find(span).unwrap();
        end = start + span.len();
        rich.add_annotation(&doc.text, start..end, AnnotationKind::InlineFootnote, "")
            .unwrap();
    }
}

#[test]
fn fc_06_shared_named_body_keeps_emphasis_and_undo_restores_definition() {
    for (text, spans, expected) in [
        (
            "A  [ref]  B [ref] C  \n[ref] First body D [ref] Second body E",
            [" [ref]  ", "[ref]", "[ref] First body", "[ref] Second body"],
            "A †B † C D † E",
        ),
        (
            "A  \n[ref] First body B  [ref]  C [ref] D [ref] Second body E",
            ["[ref] First body", " [ref]  ", "[ref]", "[ref] Second body"],
            "A B †C † D † E",
        ),
    ] {
        let mut doc = item(text);
        mark_inline_footnotes(&mut doc, &spans);
        doc.rich_text.as_mut().unwrap().apply(
            text,
            range(text, "[ref] First body"),
            FormatChange::Bold(true),
        );
        let id = doc.id;
        let mut workspace = Workspace::blank();
        workspace.project.footnote_marker.enabled = true;
        workspace.project.footnote_marker.text = "†".to_owned();
        assert!(
            workspace
                .project
                .insert(doc, workspace.project.items[0].id, None)
        );
        let body = scrivenings::body_id(id, false);
        let snapshot = |project: &Project| {
            let doc = project.get(id).unwrap();
            (doc.text.clone(), doc.rich_text.clone())
        };
        let original = snapshot(&workspace.project);
        let ctx = egui::Context::default();
        let _ = ctx.run_ui(Default::default(), |ui| {
            crate::find_view::select_editor(ui.ctx(), body, &original.0, 0..0);
            let scopes = workspace.annotation_scopes(ui, id, body, &[], None);
            assert!(workspace.convert_annotations(
                ui,
                (id, body),
                scopes,
                Direction::InspectorFootnote
            ));
            let converted = snapshot(&workspace.project);
            let doc = workspace.project.get(id).unwrap();
            assert_eq!(doc.text, expected);
            let mut linked = notes(doc).iter().collect::<Vec<_>>();
            linked.sort_by_key(|note| note.range.start);
            assert_eq!(
                linked
                    .iter()
                    .map(|note| note.body.as_str())
                    .collect::<Vec<_>>(),
                ["First body", "First body", "[ref] Second body"]
            );
            assert!(
                linked
                    .iter()
                    .all(|note| note.kind == AnnotationKind::Footnote
                        && &doc.text[note.range.clone()] == "†")
            );
            assert_ne!(linked[0].id, linked[1].id);
            for note in &linked[..2] {
                let emphasis = &note.comment_details.as_ref().unwrap().emphasis;
                assert_eq!(emphasis.len(), 1);
                assert_eq!(emphasis[0].range, 0..note.body.len());
                assert!(emphasis[0].format.bold);
            }
            assert_eq!(
                workspace.shared_text_history.action(doc, false),
                Some("Convert Footnotes")
            );
            assert!(workspace.shared_text_history.replay(
                ui,
                body,
                workspace.project.get_mut(id).unwrap(),
                false
            ));
            assert_eq!(snapshot(&workspace.project), original);
            assert!(workspace.shared_text_history.replay(
                ui,
                body,
                workspace.project.get_mut(id).unwrap(),
                true
            ));
            assert_eq!(snapshot(&workspace.project), converted);
        });
    }
}

#[test]
fn fc_07_named_matches_are_case_sensitive_and_need_no_separator() {
    let mut doc =
        item("A [x] B [X] Capital C [x]   D [x]no separator E [x] ordinary text F [missing]");
    mark_inline_footnotes(
        &mut doc,
        &[
            "[x]",
            "[X] Capital",
            "[x]   ",
            "[x]no separator",
            "[missing]",
        ],
    );
    assert!(convert_footnotes(
        &mut doc,
        Direction::InspectorFootnote,
        Some("†"),
        None
    ));
    assert_eq!(doc.text, "A † B † C †D E [x] ordinary text F †");
    let mut linked = notes(&doc).iter().collect::<Vec<_>>();
    linked.sort_by_key(|note| note.range.start);
    assert_eq!(
        linked
            .iter()
            .map(|note| note.body.as_str())
            .collect::<Vec<_>>(),
        ["no separator", "[X] Capital", "no separator", "[missing]"]
    );
}

#[test]
fn fc_08_named_definitions_stay_within_selection_and_item_boundaries() {
    let mut doc = item("Selected [scope] text Unselected [scope] Outside");
    let selection = range(&doc.text, "Selected [scope] text");
    note(&mut doc, "[scope]", AnnotationKind::InlineFootnote, "");
    let outside = note(
        &mut doc,
        "[scope] Outside",
        AnnotationKind::InlineFootnote,
        "",
    );
    assert!(convert_footnotes(
        &mut doc,
        Direction::InspectorFootnote,
        Some("†"),
        Some(selection)
    ));
    let linked = notes(&doc)
        .iter()
        .find(|note| note.kind == AnnotationKind::Footnote)
        .unwrap();
    assert_eq!(linked.body, "[scope]");
    let outside = notes(&doc).iter().find(|note| note.id == outside).unwrap();
    assert_eq!(&doc.text[outside.range.clone()], "[scope] Outside");

    let mut workspace = Workspace::blank();
    let parent = workspace.project.items[0].id;
    let docs = [
        ("A [scope] B", "[scope]"),
        ("C [scope] Outside D", "[scope] Outside"),
    ];
    let lengths = docs.map(|(text, _)| text.len());
    let ids = docs.map(|(text, marked)| {
        let mut doc = item(text);
        note(&mut doc, marked, AnnotationKind::InlineFootnote, "");
        let id = doc.id;
        assert!(workspace.project.insert(doc, parent, None));
        id
    });
    let body = scrivenings::body_id(ids[0], false);
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        let spanning = scrivenings::ConversionSelection {
            start: (ids[0], 0),
            end: (ids[1], lengths[1]),
        };
        let scopes = workspace.annotation_scopes(ui, ids[0], body, &ids, Some(spanning));
        assert!(workspace.convert_annotations(
            ui,
            (ids[0], body),
            scopes,
            Direction::InspectorFootnote
        ));
        for (id, (_, expected)) in ids.into_iter().zip(docs) {
            let doc = workspace.project.get(id).unwrap();
            assert_eq!(notes(doc).len(), 1);
            let linked = &notes(doc)[0];
            assert_eq!(linked.kind, AnnotationKind::Footnote);
            assert_eq!(linked.body, expected);
        }
    });
}

#[test]
fn fc_08_clipped_reference_does_not_use_preceding_out_of_scope_definition() {
    let mut doc = item("[scope] Outside before [scope] after");
    mark_inline_footnotes(&mut doc, &["[scope] Outside", "[scope]"]);
    let selection = range(&doc.text, "scope] after");
    assert!(convert_footnotes(
        &mut doc,
        Direction::InspectorFootnote,
        None,
        Some(selection)
    ));

    let linked = notes(&doc)
        .iter()
        .find(|note| note.kind == AnnotationKind::Footnote)
        .unwrap();
    assert_eq!(linked.body, "[scope]");
    let inline = notes(&doc)
        .iter()
        .find(|note| note.kind == AnnotationKind::InlineFootnote)
        .unwrap();
    assert_eq!(&doc.text[inline.range.clone()], "[scope] Outside");
}

#[test]
fn named_footnote_definitions_keep_preceding_linked_and_commented_whitespace() {
    let mut doc = item(" [a]\t \n[a] Alpha [b]\t \n[b] Beta");
    mark_inline_footnotes(&mut doc, &["[a]", "[a] Alpha", "[b]", "[b] Beta"]);
    let tab_offsets = doc
        .text
        .match_indices('\t')
        .map(|(at, _)| at)
        .collect::<Vec<_>>();
    let link_target = ReferenceTarget::Item(doc.id);
    let rich = doc.rich_text.as_mut().unwrap();
    rich.set_link(
        &doc.text,
        tab_offsets[0]..tab_offsets[0] + 1,
        link_target.clone(),
    );
    let comment_id = rich
        .add_annotation(
            &doc.text,
            tab_offsets[1]..tab_offsets[1] + 1,
            AnnotationKind::Comment,
            "Keep this tab",
        )
        .unwrap();

    let id = doc.id;
    let mut workspace = Workspace::blank();
    assert!(
        workspace
            .project
            .insert(doc, workspace.project.items[0].id, None)
    );
    let body = scrivenings::body_id(id, false);
    let snapshot = |project: &Project| {
        let doc = project.get(id).unwrap();
        (doc.text.clone(), doc.rich_text.clone())
    };
    let original = snapshot(&workspace.project);
    let ctx = egui::Context::default();
    let _ = ctx.run_ui(Default::default(), |ui| {
        crate::find_view::select_editor(ui.ctx(), body, &original.0, 0..0);
        let scopes = workspace.annotation_scopes(ui, id, body, &[], None);
        assert!(workspace.convert_annotations(
            ui,
            (id, body),
            scopes,
            Direction::InspectorFootnote
        ));

        let converted = snapshot(&workspace.project);
        let doc = workspace.project.get(id).unwrap();
        assert_eq!(
            doc.text,
            format!(" {FOOTNOTE_PLACEHOLDER}\t {FOOTNOTE_PLACEHOLDER}\t")
        );
        let [link] = doc.rich_text.as_ref().unwrap().links() else {
            panic!("expected the original link");
        };
        let first_tab = doc.text.find('\t').unwrap();
        assert_eq!(link.range, first_tab..first_tab + 1);
        assert_eq!(link.target, link_target);
        let comment = notes(doc)
            .iter()
            .find(|note| note.id == comment_id)
            .unwrap();
        let last_tab = doc.text.rfind('\t').unwrap();
        assert_eq!(comment.range, last_tab..last_tab + 1);
        assert_eq!(comment.body, "Keep this tab");

        let mut linked: Vec<_> = notes(doc)
            .iter()
            .filter(|note| note.kind == AnnotationKind::Footnote)
            .collect();
        linked.sort_by_key(|note| note.range.start);
        let [first, second] = linked.as_slice() else {
            panic!("expected one Inspector footnote per reference");
        };
        assert_eq!(first.body, "Alpha");
        assert_eq!(second.body, "Beta");
        assert_ne!(first.id, second.id);
        assert_eq!(first.range, 1..first_tab);
        assert_eq!(second.range, first_tab + 2..last_tab);

        assert_eq!(
            workspace.shared_text_history.action(doc, false),
            Some("Convert Footnotes")
        );
        assert!(workspace.shared_text_history.replay(
            ui,
            body,
            workspace.project.get_mut(id).unwrap(),
            false
        ));
        assert_eq!(snapshot(&workspace.project), original);
        assert!(workspace.shared_text_history.replay(
            ui,
            body,
            workspace.project.get_mut(id).unwrap(),
            true
        ));
        assert_eq!(snapshot(&workspace.project), converted);
    });
}
