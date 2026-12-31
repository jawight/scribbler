use super::*;

#[test]
fn starter_set_is_valid_and_independent_of_project_data() {
    for starter in Starter::ALL {
        let template = starter.template();
        assert_eq!(template.name, starter.name());
        let mut timeline = None;
        let mut bible = StoryBible::default();
        template.apply(&mut timeline, &mut bible).unwrap();
        match template.content {
            Content::Plot(_) => {
                let result = timeline.unwrap();
                assert_eq!(result.unit_label, "Beat");
                assert_eq!(result.scenes.len(), 4);
                assert_eq!(result.plotlines.len(), 2);
            }
            Content::SceneFields(_) => {
                let result = timeline.unwrap();
                assert_eq!(result.fields.len(), 2);
                assert!(result.scenes.is_empty());
            }
            Content::CharacterFields(_) => {
                assert!(timeline.is_none());
                assert!(bible.records.is_empty());
                assert_eq!(bible.fields.len(), 2);
            }
        }
    }
}

#[test]
fn field_type_conflicts_and_invalid_portable_refs_leave_project_untouched() {
    let mut scene_timeline = Timeline::new();
    scene_timeline.fields.push(SceneField {
        id: Uuid::new_v4(),
        name: "Tide".into(),
        paragraph: false,
    });
    let mut source = scene_timeline.clone();
    source.fields.push(SceneField {
        id: Uuid::new_v4(),
        name: "New Field".into(),
        paragraph: false,
    });
    source.fields.swap(0, 1);
    source.fields[1].paragraph = true;
    let template = Template::plot("Tide".into(), &source);
    let mut destination = Some(scene_timeline);
    let before = destination.clone();
    let mut bible = StoryBible::default();
    let before_bible = bible.clone();
    assert!(
        template
            .apply(&mut destination, &mut bible)
            .unwrap_err()
            .contains("different type")
    );
    assert_eq!(destination, before);
    assert_eq!(bible, before_bible);

    let mut scene = Scene::new(source.units[0].id, source.plotlines[0].id);
    scene.title = "Spark".into();
    scene.bible_links.push(Uuid::new_v4());
    source.scenes.push(scene);
    let malicious = Template::new("Nonportable".into(), Content::Plot(source));
    assert!(
        malicious
            .apply(&mut destination, &mut bible)
            .unwrap_err()
            .contains("project links")
    );
    assert_eq!(destination, before);
    assert_eq!(bible, before_bible);
}
