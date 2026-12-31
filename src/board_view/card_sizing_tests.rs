use super::*;
use scribbler::project::Kind;

struct Fixture {
    ctx: egui::Context,
    board: BoardView,
    project: Project,
    group: Uuid,
    second_group: Uuid,
    cards: [Uuid; 4],
    secondary: bool,
    width: f32,
}

impl Fixture {
    fn new() -> Self {
        let mut project = Project::new("Corkboard sizing");
        let group = project.items[0].id;
        let second_group = project.items[1].id;
        let cards = ["Origin", "First card", "Second card", "Viewport extent"].map(|title| {
            let card = Item::new(title, Kind::Text);
            let id = card.id;
            project.items[0].children.push(card);
            id
        });
        project.items[0].children.remove(0);
        let views = &mut project.group_views;
        views.set_arrangement(group, CardArrangement::Freeform);
        views.set_arrangement(second_group, CardArrangement::Freeform);
        for (id, position) in cards.into_iter().zip([
            CardPosition::new(0, 0),
            CardPosition::new(60, 90),
            CardPosition::new(180, 120),
            CardPosition::new(1600, 1000),
        ]) {
            views.move_card_at_width(group, id, position, 150);
        }
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        Self {
            ctx,
            board: BoardView::default(),
            project,
            group,
            second_group,
            cards,
            secondary: false,
            width: 900.0,
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        let width = self.width;
        self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 650.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                editor_zoom::workspace(ui, self.project.id, 100);
                let zoom_target = editor_zoom::pane(ui, self.secondary, false);
                editor_zoom::pane_shortcuts(ui, zoom_target, true);
                ui.menu_button("View", |ui| {
                    editor_zoom::pane_commands(ui, zoom_target, true)
                });
                self.board.draw_with_header(
                    ui,
                    &mut self.project,
                    self.group,
                    self.secondary,
                    true,
                    &mut FilterTextOptions::default(),
                    |ui, _| { ui.heading("Demo: Scenes"); },
                );
            },
        )
    }

    fn click(&mut self, label: &str) {
        self.frame(Vec::new());
        let output = self.frame(Vec::new());
        let position = output
            .shapes
            .iter()
            .rev()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .or_else(|| crate::toolbar_icons::control_position(&output, label))
            .unwrap_or_else(|| panic!("Missing control {label}"));
        self.frame(vec![
            egui::Event::PointerMoved(position),
            pointer(position, true),
        ]);
        self.frame(vec![pointer(position, false)]);
    }

    fn select_mode(&mut self, label: &str) {
        self.click("Corkboard Mode");
        // Use the last matching label to target the dropdown option when already selected.
        self.click(label);
    }

    fn set_width_with_slider(&mut self, width: u32) {
        self.click("Corkboard Options");
        self.click(&self.sizing().width.to_string());
        self.frame(vec![key(egui::Key::A, egui::Modifiers::COMMAND)]);
        self.frame(vec![egui::Event::Text(width.to_string())]);
        self.frame(vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
        assert_eq!(self.sizing().width, width);
        self.frame(vec![key(egui::Key::Escape, egui::Modifiers::NONE)]);
    }

    fn set_ratio_with_slider(&mut self, selected: CardRatio) {
        self.click("Corkboard Options");
        self.click(self.sizing().ratio.label());
        self.frame(vec![key(egui::Key::A, egui::Modifiers::COMMAND)]);
        self.frame(vec![egui::Event::Text(selected.label().into())]);
        self.frame(vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
        assert_eq!(self.sizing().ratio, selected);
        self.close_options();
    }

    fn control_disabled(&mut self, label: &str) -> bool {
        self.ctx.enable_accesskit();
        let output = self.frame(Vec::new());
        let nodes = output.platform_output.accesskit_update.unwrap().nodes;
        nodes
            .iter()
            .find_map(|(_, node)| {
                let name = node.label()?;
                (name == label
                    || name
                        .strip_prefix(label)
                        .is_some_and(|suffix| suffix.starts_with(' ')))
                .then(|| node.is_disabled())
            })
            .unwrap_or_else(|| {
                let available: Vec<_> = nodes.iter().filter_map(|(_, node)| node.label()).collect();
                panic!("Missing accessible control {label}. Available labels: {available:?}")
            })
    }

    fn close_options(&mut self) {
        self.frame(vec![key(egui::Key::Escape, egui::Modifiers::NONE)]);
    }

    fn slider_rail(&mut self, label: &str) -> Rect {
        let output = self.frame(Vec::new());
        let label_y = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.visual_bounding_rect().center().y)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing slider {label}"));
        let spacing = &self.ctx.global_style().spacing;
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(shape)
                    if (shape.rect.width() - spacing.slider_width).abs() < 0.5
                        && (shape.rect.height() - spacing.slider_rail_height).abs() < 0.5
                        && (shape.rect.center().y - label_y).abs() < 6.0 =>
                {
                    Some(shape.rect)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing slider rail for {label}"))
    }

    fn move_pointer(&mut self, position: egui::Pos2) {
        self.frame(vec![egui::Event::PointerMoved(position)]);
    }

    fn press(&mut self, position: egui::Pos2) {
        self.frame(vec![
            egui::Event::PointerMoved(position),
            pointer(position, true),
        ]);
    }

    fn release(&mut self, position: egui::Pos2) {
        self.frame(vec![pointer(position, false)]);
    }

    fn shortcut(&mut self, zoom_in: bool) {
        let button = if zoom_in {
            egui::Key::Period
        } else {
            egui::Key::Comma
        };
        let modifiers = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        self.frame(vec![key(button, modifiers)]);
        self.frame(vec![egui::Event::Key {
            key: button,
            physical_key: Some(button),
            pressed: false,
            repeat: false,
            modifiers,
        }]);
    }

    fn set_width(&mut self, width: u32) {
        let sizing = CardSizing {
            width,
            ..self.sizing()
        };
        self.project
            .group_views
            .set_card_sizing(self.secondary, sizing);
    }

    fn sizing(&self) -> CardSizing {
        self.project.group_views.card_sizing(self.secondary)
    }

    fn card_rect(&mut self, title: &str) -> Rect {
        card_rect(&self.frame(Vec::new()), title)
    }
}

fn pointer(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        modifiers,
        pressed: true,
        repeat: false,
    }
}

fn card_rect(output: &egui::FullOutput, title: &str) -> Rect {
    output
        .shapes
        .windows(2)
        .find_map(|pair| match (&pair[0].shape, &pair[1].shape) {
            (egui::Shape::Rect(card), egui::Shape::Text(text)) if text.galley.text() == title => {
                Some(card.rect)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing card {title}"))
}

#[test]
fn e_fci_03_imported_cards_use_canvas_width_at_both_sizes() {
    let mut fixture = Fixture::new();
    let [draft, research, trash] = [fixture.group, fixture.second_group, Uuid::new_v4()];
    let [origin, first, second, negative] = fixture.cards;
    let package = std::env::temp_dir().join(format!("scribbler-fci-ui-{}.scriv", Uuid::new_v4()));
    std::fs::create_dir_all(package.join("Files/Data")).unwrap();
    std::fs::write(
        package.join("Test.scrivx"),
        format!(
            r#"
        <ScrivenerProject Version="2.0"><Binder>
          <BinderItem UUID="{draft}" Type="DraftFolder">
            <CorkboardAndOutliner><CorkboardSettings>
            <Arrangement>Freeform</Arrangement><FreeformCorkboardDocuments>
              <IndexCardBinderUUID Position="1.156667,0.033333">{first}</IndexCardBinderUUID>
              <IndexCardBinderUUID Position="0.166667,0.123333">{second}</IndexCardBinderUUID>
              <IndexCardBinderUUID Position="-1,-1">{negative}</IndexCardBinderUUID>
              <IndexCardBinderUUID Position="0,0">{origin}</IndexCardBinderUUID>
            </FreeformCorkboardDocuments></CorkboardSettings></CorkboardAndOutliner>
            <Children>
              <BinderItem UUID="{origin}" Type="Text"><Title>Origin</Title></BinderItem>
              <BinderItem UUID="{first}" Type="Text"><Title>First card</Title></BinderItem>
              <BinderItem UUID="{second}" Type="Text"><Title>Second card</Title></BinderItem>
              <BinderItem UUID="{negative}" Type="Text"><Title>Negative</Title></BinderItem>
            </Children>
          </BinderItem>
          <BinderItem UUID="{research}" Type="ResearchFolder"/>
          <BinderItem UUID="{trash}" Type="TrashFolder"/>
        </Binder></ScrivenerProject>"#
        ),
    )
    .unwrap();
    let imported = scribbler::interchange::import_scrivener(&package);
    std::fs::remove_dir_all(package).unwrap();
    fixture.project = imported.unwrap();
    for (width, x_y_first, x_y_second) in [
        (300, egui::vec2(347.0, 10.0), egui::vec2(50.0, 37.0)),
        (150, egui::vec2(174.0, 5.0), egui::vec2(25.0, 18.0)),
    ] {
        fixture.set_width_with_slider(width);
        let output = fixture.frame(Vec::new());
        let board_origin = card_rect(&output, "Origin").min;
        assert_eq!(
            card_rect(&output, "First card").min - board_origin,
            x_y_first
        );
        assert_eq!(
            card_rect(&output, "Second card").min - board_origin,
            x_y_second
        );
        assert_eq!(card_rect(&output, "Negative").min, board_origin);
    }
    assert_eq!(
        fixture
            .project
            .group_views
            .saved_position(draft, first)
            .unwrap()
            .coordinates(),
        [1.156667, 0.033333],
    );
}

#[test]
fn e_fcs_01_slider_changes_measured_width_and_default_height() {
    let mut fixture = Fixture::new();
    assert_eq!(fixture.card_rect("Origin").size(), egui::vec2(300.0, 200.0));
    assert_eq!(fixture.sizing().ratio, CardRatio::SixByFour);
    fixture.click("Corkboard Options");
    let rail = fixture.slider_rail("Card Size");
    let min = egui::pos2(rail.left() + 1.0, rail.center().y);
    let max = egui::pos2(rail.right() - 1.0, rail.center().y);
    fixture.press(min);
    assert_eq!(fixture.sizing().width, 100);
    fixture.move_pointer(max);
    assert_eq!(fixture.sizing().width, 750);
    fixture.release(max);
    fixture.close_options();

    fixture.set_width_with_slider(150);
    assert_eq!(fixture.card_rect("Origin").size(), egui::vec2(150.0, 100.0));
    fixture.set_width_with_slider(300);
    assert_eq!(fixture.card_rect("Origin").size(), egui::vec2(300.0, 200.0));

    fixture.click("Corkboard Options");
    let rail = fixture.slider_rail("Ratio");
    let stop = |index: usize| {
        egui::pos2(
            egui::lerp(rail.left() + 8.0..=rail.right() - 8.0, index as f32 / 8.0),
            rail.center().y,
        )
    };
    let labels = [
        "5 × 2", "5 × 3", "6 × 4", "5 × 4", "5 × 5", "5 × 6", "5 × 7", "5 × 8", "5 × 9",
    ];
    let heights = [
        120.0, 180.0, 200.0, 240.0, 300.0, 360.0, 420.0, 480.0, 540.0,
    ];
    fixture.press(stop(0));
    for _ in 0..2 {
        for index in (0..9).chain((0..9).rev()) {
            fixture.move_pointer(stop(index));
            assert_eq!(fixture.sizing().ratio.label(), labels[index]);
            assert_eq!(
                fixture.card_rect("Origin").size(),
                egui::vec2(300.0, heights[index])
            );
        }
    }
    fixture.release(stop(0));
}

#[test]
fn e_fcs_02_view_menu_and_shortcuts_use_slider_width() {
    let mut fixture = Fixture::new();
    fixture.set_width_with_slider(260);
    fixture.click("View");
    fixture.click("Zoom In");
    assert_eq!(fixture.sizing().width, 275);

    fixture.set_width(260);
    fixture.shortcut(false);
    assert_eq!(fixture.sizing().width, 250);
    fixture.shortcut(true);
    assert_eq!(fixture.sizing().width, 275);

    fixture.set_width(250);
    fixture.click("View");
    fixture.click("Zoom Out");
    assert_eq!(fixture.sizing().width, 225);
    for _ in 0..6 {
        fixture.shortcut(false);
    }
    assert_eq!(fixture.sizing().width, 100);
    fixture.click("View");
    assert!(fixture.control_disabled("Zoom Out"));
    assert!(!fixture.control_disabled("Zoom In"));
    fixture.close_options();

    fixture.set_width(MAX_CARD_WIDTH - 1);
    fixture.shortcut(true);
    fixture.shortcut(true);
    assert_eq!(fixture.sizing().width, MAX_CARD_WIDTH);
    fixture.click("View");
    assert!(fixture.control_disabled("Zoom In"));
    assert!(!fixture.control_disabled("Zoom Out"));
}

#[test]
fn e_fcs_03_width_scales_origins_ratio_changes_height_and_scroll_is_separate() {
    let mut fixture = Fixture::new();
    fixture.set_width(150);
    fixture.board.reveal_card(false, fixture.cards[0]);
    let orig = fixture.frame(Vec::new());
    let origin = card_rect(&orig, "Origin").min;
    let cards = ["First card", "Second card"];
    assert_eq!(
        cards.map(|card| card_rect(&orig, card).min - origin),
        [egui::vec2(60.0, 90.0), egui::vec2(180.0, 120.0),]
    );

    fixture.frame(vec![
        egui::Event::PointerMoved(origin + egui::vec2(220.0, 200.0)),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            phase: egui::TouchPhase::Move,
            delta: egui::vec2(-42.0, -53.0),
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    let scrolled = (0..8).map(|_| fixture.frame(Vec::new())).last().unwrap();
    let offset = origin - card_rect(&scrolled, "Origin").min;
    assert!(offset.x > 0.0 && offset.y > 0.0, "scroll offset {offset:?}");

    fixture.set_width(300);
    let wide = fixture.frame(Vec::new());
    let wide_origin = card_rect(&wide, "Origin").min;
    assert_eq!(
        cards.map(|card| card_rect(&wide, card).min - wide_origin),
        [egui::vec2(120.0, 180.0), egui::vec2(360.0, 240.0),]
    );
    fixture.set_ratio_with_slider(CardRatio::FiveByFive);
    let square = fixture.frame(Vec::new());
    let square_origin = card_rect(&square, "Origin").min;
    for title in cards {
        assert_eq!(
            card_rect(&square, title).min - square_origin,
            card_rect(&wide, title).min - wide_origin,
        );
        assert_eq!(card_rect(&square, title).size(), egui::vec2(300.0, 300.0));
    }
    fixture.set_ratio_with_slider(CardRatio::SixByFour);
    fixture.set_width(150);
    let restored = fixture.frame(Vec::new());
    let restored_origin = card_rect(&restored, "Origin").min;
    for title in cards {
        assert_eq!(
            card_rect(&restored, title).min - restored_origin,
            card_rect(&orig, title).min - origin,
        );
    }
    assert_eq!(
        fixture
            .project
            .group_views
            .saved_position(fixture.group, fixture.cards[1])
            .unwrap()
            .coordinates(),
        [0.4, 0.6]
    );
}

#[test]
fn e_fcs_04_settings_follow_each_split_across_groups_and_reopen() {
    let mut fixture = Fixture::new();
    fixture.set_width(150);
    fixture.secondary = true;
    fixture.set_width(300);
    fixture.set_ratio_with_slider(CardRatio::FiveByFive);
    assert_eq!(fixture.card_rect("Origin").size(), egui::vec2(300.0, 300.0));
    let original = fixture.group;
    fixture.group = fixture.second_group;
    fixture.frame(Vec::new());
    assert_eq!(fixture.sizing().width, 300);
    assert_eq!(fixture.sizing().ratio, CardRatio::FiveByFive);
    fixture.group = original;
    fixture.secondary = false;
    assert_eq!(fixture.card_rect("Origin").size(), egui::vec2(150.0, 100.0));

    let path = std::env::temp_dir().join(format!("scribbler-fcs-{}.scbr", Uuid::new_v4()));
    fixture.project.write(&path).unwrap();
    fixture.project = Project::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    fixture.board = BoardView::default();
    assert_eq!(fixture.card_rect("Origin").size(), egui::vec2(150.0, 100.0));
    fixture.secondary = true;
    assert_eq!(fixture.card_rect("Origin").size(), egui::vec2(300.0, 300.0));
    assert_eq!(
        fixture
            .project
            .group_views
            .saved_position(original, fixture.cards[2])
            .unwrap()
            .coordinates(),
        [1.2, 0.8]
    );

    let mut legacy = Fixture::new();
    legacy.project.group_views = Default::default();
    let legacy_path = std::env::temp_dir().join(format!(
        "scribbler-fcs-legacy-{}.scbr",
        Uuid::new_v4()
    ));
    legacy.project.write(&legacy_path).unwrap();
    let mut historical: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&legacy_path).unwrap()).unwrap();
    historical["project"]["group_views"] = serde_json::json!({
        "positions": {
            legacy.group.to_string(): {
                legacy.cards[1].to_string(): { "x": 97, "y": 33 }
            }
        }
    });
    std::fs::write(&legacy_path, serde_json::to_vec(&historical).unwrap()).unwrap();
    for _ in 0..2 {
        legacy.project = Project::read(&legacy_path).unwrap();
        legacy.board = BoardView::default();
        if legacy
            .project
            .group_views
            .arrangement(legacy.group)
            .is_none()
        {
            legacy.select_mode("Freeform");
        }
        let output = legacy.frame(Vec::new());
        let origin = card_rect(&output, "Origin");
        assert_eq!(origin.size(), egui::vec2(180.0, 100.0));
        assert_eq!(
            card_rect(&output, "First card").min - origin.min,
            egui::vec2(97.0, 33.0)
        );
        assert_eq!(
            card_rect(&output, "Viewport extent").min - origin.min,
            egui::vec2(0.0, 116.0)
        );
        legacy.project.write(&legacy_path).unwrap();
    }
    std::fs::remove_file(legacy_path).unwrap();

    fixture.project = Project::new("Separate project");
    assert_eq!(fixture.sizing(), CardSizing::default());
}

#[test]
fn e_fcs_05_freeform_and_label_lanes_ignore_linear_automatic_fit() {
    let mut fixture = Fixture::new();
    let sizing = CardSizing {
        width: 150,
        cards_across: 3,
        fit_editor: true,
        ..CardSizing::default()
    };
    fixture.project.group_views.set_card_sizing(false, sizing);
    fixture.select_mode("Ordered");
    fixture.frame(Vec::new());
    fixture.shortcut(true);
    assert_eq!(fixture.sizing().width, 150);

    fixture.select_mode("Label Lanes");
    fixture.frame(Vec::new());
    fixture.shortcut(true);
    assert_eq!(fixture.sizing().width, 175);

    fixture.select_mode("Freeform");
    fixture.frame(Vec::new());
    fixture.set_width_with_slider(300);
    fixture.set_ratio_with_slider(CardRatio::FiveByFive);
    assert_eq!(fixture.card_rect("Origin").size(), egui::vec2(300.0, 300.0));
    assert!(fixture.sizing().fit_editor);
    assert_eq!(fixture.sizing().cards_across, 3);
    fixture.click("Corkboard Options");
    for label in ["Cards Across", "Size to Fit Editor", "Spacing"] {
        assert!(
            fixture.control_disabled(label),
            "{label} should be disabled"
        );
    }
    for label in ["Ratio", "Card Size"] {
        assert!(
            !fixture.control_disabled(label),
            "{label} should be enabled"
        );
    }
    assert!(fixture.sizing().fit_editor);
}

#[test]
fn corkboard_toolbar_wraps_and_retains_filter_and_card_details() {
    let mut fixture = Fixture::new();
    let labels = [
        "Corkboard Mode",
        "Corkboard Options",
        "Card details",
        "Filter",
        "Commit Card Order",
    ];
    let positions = |output: &egui::FullOutput| {
        labels.map(|label| crate::toolbar_icons::control_position(output, label).unwrap())
    };
    let wide_frame = fixture.frame(Vec::new());
    let title_y = wide_frame.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Text(text) if text.galley.text() == "Demo: Scenes" => {
            Some(text.visual_bounding_rect().center().y)
        }
        _ => None,
    }).unwrap();
    let wide = positions(&wide_frame);
    assert!(wide.iter().all(|position| (position.y - title_y).abs() < 6.0));

    fixture.width = 170.0;
    fixture.frame(Vec::new());
    let narrow = positions(&fixture.frame(Vec::new()));
    assert!(narrow.iter().all(|position| position.x < fixture.width), "{narrow:?}");
    assert!(narrow[4].y > narrow[0].y);

    fixture.click("Card details");
    fixture.click("Status");
    assert!(fixture.board.panes[0].decorations[1]);
    fixture.frame(vec![key(egui::Key::Escape, egui::Modifiers::NONE)]);
    let output = fixture.frame(Vec::new());
    let (filter_id, _) = output.platform_output.accesskit_update.unwrap().nodes.into_iter()
        .find(|(_, node)| node.label() == Some("Filter"))
        .unwrap();
    fixture.frame(vec![egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action: egui::accesskit::Action::Focus,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: filter_id,
        data: None,
    })]);
    fixture.frame(vec![key(egui::Key::Space, egui::Modifiers::NONE)]);
    assert!(fixture.board.panes[0].filter.open);
    fixture.frame(vec![egui::Event::Text("Origin".into())]);
    fixture.click("Additional Criteria");
    assert!(fixture.control_disabled("Commit Card Order"));
    fixture.click("Done");
    assert!(!fixture.board.panes[0].filter.open);
    fixture.click("Filter");
    let filter = &fixture.board.panes[0].filter;
    assert!(filter.open && filter.additional);
    assert_eq!(filter.query, "Origin");
}

#[test]
fn dragging_at_resized_width_keeps_drop_origin_and_scales_on_later_resize() {
    let mut fixture = Fixture::new();
    fixture.set_width(300);
    let rect = fixture.card_rect("Second card");
    let from = rect.center();
    let to = from + egui::vec2(62.0, 34.0);
    fixture.frame(vec![egui::Event::PointerMoved(from), pointer(from, true)]);
    fixture.frame(vec![egui::Event::PointerMoved(to)]);
    fixture.frame(vec![pointer(to, false)]);
    assert_eq!(
        fixture.card_rect("Second card").min,
        rect.min + egui::vec2(62.0, 34.0)
    );
    fixture.set_width(150);
    let output = fixture.frame(Vec::new());
    assert_eq!(
        card_rect(&output, "Second card").min - card_rect(&output, "Origin").min,
        egui::vec2(211.0, 137.0),
    );
}

mod import;
