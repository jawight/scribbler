use super::*;
use crate::{scrivenings, text_group_navigation::View};
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, Shape, vec2};
use scribbler::{preferences::SidebarRouting, project::Item};

struct Harness {
    workspace: Workspace,
    ctx: egui::Context,
    frame: eframe::Frame,
    draft: Uuid,
    first: Uuid,
    second: Uuid,
    third: Uuid,
}

impl Harness {
    fn new() -> Self {
        let mut workspace = Workspace::blank();
        let first = workspace.selected.unwrap();
        workspace.project.get_mut(first).unwrap().title = "First manuscript".into();
        workspace.project.get_mut(first).unwrap().text = "First body".into();
        let mut second = Item::new("Second manuscript", Kind::Text);
        second.text = "Second body".into();
        let mut third = Item::new("Third manuscript", Kind::Text);
        third.text = "Third body".into();
        let draft = workspace.project.items[0].id;
        let (second_id, third_id) = (second.id, third.id);
        workspace.project.items[0].children.extend([second, third]);
        workspace.project.items[0].expanded = true;
        workspace.set_binder_routing(SidebarRouting::Neither);
        let mut harness = Self {
            workspace,
            ctx: Default::default(),
            frame: eframe::Frame::_new_kittest(),
            draft,
            first,
            second: second_id,
            third: third_id,
        };
        harness.run(Vec::new());
        harness
    }

    fn run(&mut self, events: Vec<Event>) -> egui::FullOutput {
        self.ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 1000.0))),
                ..Default::default()
            },
            |ui| eframe::App::ui(&mut self.workspace, ui, &mut self.frame),
        )
    }

    fn position(&mut self, label: &str, right_of: f32) -> Pos2 {
        fn find(shape: &Shape, label: &str, right_of: f32) -> Option<Pos2> {
            match shape {
                Shape::Text(text) if text.galley.text() == label => {
                    let center = text.visual_bounding_rect().center();
                    (center.x > right_of).then_some(center)
                }
                Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, label, right_of)),
                _ => None,
            }
        }
        let output = self.run(Vec::new());
        let mut positions = output
            .shapes
            .iter()
            .filter_map(|shape| find(&shape.shape, label, right_of));
        let pos = if label == "Open" || right_of > 0.0 {
            positions.next_back()
        } else {
            positions.next()
        };
        pos.unwrap_or_else(|| panic!("Missing {label} to the right of {right_of}"))
    }

    fn click_at(&mut self, pos: Pos2, button: PointerButton) {
        self.run(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.run(vec![Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
    }

    fn click(&mut self, label: &str, right_of: f32, button: PointerButton) {
        let pos = self.position(label, right_of);
        self.click_at(pos, button);
    }

    fn main_menu(&mut self) {
        for label in ["Navigate", "Open", "in Copyholder"] {
            self.click(label, 0.0, PointerButton::Primary);
        }
        self.run(Vec::new());
    }

    fn context_menu(&mut self, item: &str, right_of: f32) {
        self.click(item, right_of, PointerButton::Secondary);
        self.click("Open", 0.0, PointerButton::Primary);
        self.click("in Copyholder", 0.0, PointerButton::Primary);
        self.run(Vec::new());
    }

    fn focus(&mut self, body: Id) {
        self.ctx.memory_mut(|memory| memory.request_focus(body));
        self.run(Vec::new());
        self.assert_focus(body);
    }

    fn assert_focus(&self, body: Id) {
        assert_eq!(self.ctx.memory(|memory| memory.focused()), Some(body));
    }

    fn target(&self, secondary: bool) -> Option<Uuid> {
        self.workspace.copyholders.navigation_item(secondary)
    }
}

#[test]
fn osc_01_binder_main_menu_opens_and_context_menu_replaces() {
    let mut h = Harness::new();
    h.click("Second manuscript", 0.0, PointerButton::Primary);
    assert_eq!(h.target(false), None);
    let before = h.workspace.pane_location(false);
    h.main_menu();
    assert_eq!(h.target(false), Some(h.second));
    assert_eq!(h.workspace.pane_location(false), before);
    let instance = h.workspace.copyholders.panes[0].as_ref().unwrap().instance;
    h.context_menu("Third manuscript", 0.0);
    assert_eq!(h.target(false), Some(h.third));
    assert_eq!(
        h.workspace.copyholders.panes[0].as_ref().unwrap().instance,
        instance
    );
    assert_eq!(h.workspace.pane_location(false), before);
}

#[test]
fn osc_02_split_routes_editor_and_context_sources_and_delivers_focus() {
    let mut h = Harness::new();
    h.workspace.open_in_pane(Some(h.second), true);
    h.workspace.copyholders.load(false, h.third, true, false);
    h.workspace.copyholders.load(true, h.first, true, false);
    h.run(Vec::new());
    for (side, item) in [(false, h.first), (true, h.second)] {
        let body = scrivenings::body_id(item, side);
        h.focus(body);
        h.workspace.active_secondary = side;
        let other = h.target(!side);
        h.main_menu();
        assert_eq!(h.target(side), Some(item));
        assert_eq!(h.target(!side), other);
        h.assert_focus(body);
        h.run(vec![Event::Text("!".into())]);
        assert!(h.workspace.project.get(item).unwrap().text.contains('!'));
    }

    h.workspace.copyholders.load(true, h.third, true, false);
    h.run(Vec::new());
    let instance = h.workspace.copyholders.panes[1].as_ref().unwrap().instance;
    h.focus(Id::new(("copyholder", instance)).with(h.third));
    h.main_menu();
    assert_eq!(h.target(true), Some(h.second));
    h.assert_focus(Id::new(("copyholder", instance)).with(h.second));
    h.run(vec![Event::Text("?".into())]);
    assert!(
        h.workspace
            .project
            .get(h.second)
            .unwrap()
            .text
            .contains('?')
    );
    assert!(!h.workspace.project.get(h.third).unwrap().text.contains('?'));
    assert_eq!(h.workspace.selected, Some(h.first));
    assert_eq!(h.workspace.secondary, Some(h.second));

    for mode in [View::Outline, View::Corkboard] {
        h.workspace.open_in_pane(Some(h.draft), true);
        h.workspace.set_preferred_group_view(true, mode);
        h.workspace
            .board
            .select_duplicates(h.draft, true, vec![h.second, h.first]);
        h.run(Vec::new());
        assert_eq!(h.workspace.editor_mode(true), Some(mode));
        h.context_menu("Second manuscript", 700.0);
        assert_eq!(h.target(true), Some(h.first), "{mode:?}");
        assert_eq!(h.target(false), Some(h.first));
        assert_eq!(h.workspace.secondary, Some(h.draft));
    }
}

#[test]
fn osc_03_scrivenings_uses_caret_segment_and_retains_manuscript_focus() {
    let mut h = Harness::new();
    h.workspace.open_in_pane(Some(h.draft), false);
    h.workspace
        .set_preferred_group_view(false, View::Scrivenings);
    h.run(Vec::new());
    let body = scrivenings::body_id(h.second, false);
    h.focus(body);
    h.main_menu();
    assert_eq!(h.target(false), Some(h.second));
    assert_eq!(h.workspace.selected, Some(h.draft));
    assert_eq!(h.workspace.editor_mode(false), Some(View::Scrivenings));
    h.assert_focus(body);
    h.run(vec![Event::Text("!".into())]);
    assert!(
        h.workspace
            .project
            .get(h.second)
            .unwrap()
            .text
            .contains('!')
    );
    assert_eq!(h.workspace.project.get(h.first).unwrap().text, "First body");
}

#[test]
fn osc_04_eligibility_order_and_audible_feedback() {
    let mut h = Harness::new();
    h.workspace.opml_focused_editor = None;
    let collection = crate::collection_editor::SEARCH_RESULTS;
    for (selection, result) in [
        (vec![], None),
        (vec![h.second, h.draft], None),
        (vec![collection, h.first], None),
        (vec![h.second, h.first], Some(h.second)),
    ] {
        assert_eq!(selection_target(&h.workspace.project, &selection), result);
    }

    for selection in [vec![], vec![h.second, h.draft]] {
        h.workspace.detached_binder_selection = selection.clone();
        let request = h.workspace.copyholder_menu_source(&h.ctx);
        assert_eq!(
            selection_target(&h.workspace.project, &request.selection),
            None
        );
        h.workspace.queue_copyholder_context(false, Some(selection));
        let mut heard = false;
        h.workspace
            .finish_selection_copyholder_with_feedback(&h.ctx, || heard = true);
        assert!(heard);
        assert_eq!(h.target(false), None);
    }
    h.workspace.detached_binder_selection = vec![h.second, h.draft];
    h.context_menu("Second manuscript", 0.0);
    assert_eq!(h.target(false), None);
    h.workspace.queue_binder_copyholder(h.second);
    let mut heard = false;
    h.workspace
        .finish_selection_copyholder_with_feedback(&h.ctx, || heard = true);
    assert!(heard);

    h.workspace.detached_binder_selection = vec![h.second, Uuid::new_v4(), h.first];
    h.main_menu();
    assert_eq!(h.target(false), Some(h.first));
}
