use std::ops::Range;

use crate::{Workspace, egui};
use scribbler::project_search::{SearchOptions, manuscript_highlight_ranges};
use uuid::Uuid;

#[derive(Clone, PartialEq, Eq)]
struct Criteria {
    collection: Uuid,
    query: String,
    options: SearchOptions,
}

#[derive(Default)]
pub(super) struct EditorHighlights {
    criteria: Option<Criteria>,
    hidden: [bool; 2],
}

impl EditorHighlights {
    pub(super) fn revisit(&mut self, secondary: bool) {
        self.hidden[usize::from(secondary)] = false;
    }

    pub(super) fn hide(&mut self, secondary: bool) {
        self.hidden[usize::from(secondary)] = true;
    }
}

impl Workspace {
    pub(super) fn prepare_search_highlights(
        &mut self,
        ui: &egui::Ui,
        body: egui::Id,
        secondary: bool,
    ) -> bool {
        let criteria = if self.binder_visible && self.focus.is_none() {
            self.sidebar_search_collection()
                .filter(|_| !self.search.query.is_empty() && self.search.options.includes_text())
                .map(|collection| Criteria {
                    collection,
                    query: self.search.query.clone(),
                    options: self.search.options.clone(),
                })
        } else {
            None
        };
        let state = &mut self.search_highlights;
        if state.criteria != criteria || !self.preferences.typing_clears_search_highlights {
            state.hidden = [false; 2];
        }
        state.criteria = criteria;
        let criteria = state
            .criteria
            .as_ref()
            .filter(|_| !state.hidden[usize::from(secondary)]);
        let id = egui::Id::new("project search highlight layout");
        if let Some(criteria) = criteria {
            let pass = ui.ctx().cumulative_pass_nr();
            ui.data_mut(|data| data.insert_temp(id, (pass, body, criteria.clone())));
        } else {
            ui.data_mut(|data| data.remove::<(u64, egui::Id, Criteria)>(id));
        }
        criteria.is_some()
            && self.preferences.typing_clears_search_highlights
            && ui.is_enabled()
            && ui.memory(|memory| memory.has_focus(body))
            && ui.input(|input| {
                input.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::Text(value) | egui::Event::Ime(egui::ImeEvent::Commit(value))
                            if !value.is_empty()
                    )
                })
            })
    }
}

pub(super) fn paint(ui: &egui::Ui, body: egui::Id, layout: &mut egui::text::LayoutJob) {
    let id = egui::Id::new("project search highlight layout");
    let Some((pass, editor, criteria)) =
        ui.data(|data| data.get_temp::<(u64, egui::Id, Criteria)>(id))
    else {
        return;
    };
    if editor != body || pass != ui.ctx().cumulative_pass_nr() {
        return;
    }
    let ranges = manuscript_highlight_ranges(&layout.text, &criteria.query, &criteria.options);
    let background = if ui.visuals().dark_mode {
        egui::Color32::from_rgb(99, 75, 23)
    } else {
        egui::Color32::from_rgb(255, 224, 133)
    };
    paint_ranges(layout, &ranges, background);
}

fn paint_ranges(
    layout: &mut egui::text::LayoutJob,
    ranges: &[Range<usize>],
    background: egui::Color32,
) {
    if ranges.is_empty() {
        return;
    }
    let mut first = 0;
    let mut sections = Vec::with_capacity(layout.sections.len() + ranges.len() * 2);
    for section in std::mem::take(&mut layout.sections) {
        if section.byte_range.is_empty() {
            sections.push(section);
            continue;
        }
        let mut start = section.byte_range.start;
        let mut leading = section.leading_space;
        while start < section.byte_range.end {
            while ranges.get(first).is_some_and(|range| range.end <= start) {
                first += 1;
            }
            let mut end = section.byte_range.end;
            let mut format = section.format.clone();
            if let Some(range) = ranges.get(first) {
                if range.contains(&start) {
                    end = end.min(range.end);
                    format.background = background;
                } else {
                    end = end.min(range.start);
                }
            }
            sections.push(egui::text::LayoutSection {
                leading_space: leading,
                byte_range: start..end,
                format,
            });
            start = end;
            leading = 0.0;
        }
    }
    layout.sections = sections;
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribbler::{
        preferences::Preferences,
        project::{Item, Kind},
        project_search::SearchMatch,
    };

    fn fixture(enabled: bool) -> (Workspace, Uuid, Uuid) {
        let mut workspace = Workspace::blank();
        workspace.preferences.typing_clears_search_highlights = enabled;
        let left = workspace.selected.unwrap();
        workspace.project.get_mut(left).unwrap().text = "Start needle and needle".into();
        let mut right = Item::new("Other", Kind::Text);
        right.text = "Other needle and needle".into();
        let right_id = right.id;
        workspace.project.items[0].children.push(right);
        workspace.start_project_search("needle".into(), SearchOptions::factory());
        (workspace, left, right_id)
    }

    fn frame(
        context: &egui::Context,
        workspace: &mut Workspace,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        context.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1800.0, 900.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                if workspace.secondary.is_some() {
                    ui.columns(2, |panes| {
                        workspace.editor_content(&mut panes[0], false);
                        workspace.editor_content(&mut panes[1], true);
                    });
                } else {
                    workspace.editor_content(ui, false);
                }
            },
        )
    }

    fn marked_terms(output: &egui::FullOutput, starts_with: &str) -> Vec<String> {
        let matches = |shape: &egui::Shape| -> Vec<String> {
            let egui::Shape::Text(text) = shape else {
                return Vec::new();
            };
            let job = &text.galley.job;
            if !job.text.starts_with(starts_with) {
                return Vec::new();
            }
            job.sections
                .iter()
                .filter(|section| {
                    [
                        egui::Color32::from_rgb(99, 75, 23),
                        egui::Color32::from_rgb(255, 224, 133),
                    ]
                    .contains(&section.format.background)
                })
                .map(|section| job.text[section.byte_range.clone()].to_owned())
                .collect()
        };
        output
            .shapes
            .iter()
            .flat_map(|shape| matches(&shape.shape))
            .collect()
    }

    #[test]
    fn tcsh_01_typing_changes_only_project_search_marks_in_the_active_editor() {
        for enabled in [false, true] {
            let (mut workspace, left, right) = fixture(enabled);
            workspace.open_in_pane(Some(right), true);
            let ctx = egui::Context::default();
            let body = egui::Id::new(("body", left, false));
            crate::find_view::select_and_scroll(
                &ctx,
                body,
                &workspace.project.get(left).unwrap().text,
                0..0,
                true,
            );
            let initial = frame(&ctx, &mut workspace, Vec::new());
            assert_eq!(marked_terms(&initial, "Start"), ["needle", "needle"]);
            assert_eq!(marked_terms(&initial, "Other"), ["needle", "needle"]);

            frame(&ctx, &mut workspace, vec![egui::Event::Text("X".into())]);
            let output = frame(&ctx, &mut workspace, Vec::new());
            let item = workspace.project.get(left).unwrap();
            assert_eq!(item.text, "XStart needle and needle");
            assert_eq!(
                crate::rich_view::cursor_bytes(&ctx, body, &item.text),
                Some(1..1)
            );
            assert!(ctx.memory(|memory| memory.has_focus(body)));
            assert_eq!(workspace.search.query, "needle");
            assert_eq!(
                marked_terms(&output, "XStart").len(),
                if enabled { 0 } else { 2 }
            );
            assert_eq!(marked_terms(&output, "Other"), ["needle", "needle"]);

            workspace.open_in_pane(Some(right), false);
            workspace.open_in_pane(Some(left), false);
            let revisited = frame(&ctx, &mut workspace, Vec::new());
            assert_eq!(marked_terms(&revisited, "XStart"), ["needle", "needle"]);
        }
    }

    #[test]
    fn tcsh_02_scrivenings_hides_marks_in_all_members_and_local_find_keeps_its_query() {
        let (mut workspace, left, right) = fixture(true);
        let draft = workspace.project.items[0].id;
        workspace.open_in_pane(Some(draft), false);
        workspace.continuous[0] = true;
        workspace.find.seed_literal("unrelated local find");
        let ctx = egui::Context::default();
        let body = egui::Id::new(("body", right, false));
        crate::find_view::select_and_scroll(
            &ctx,
            body,
            &workspace.project.get(right).unwrap().text,
            0..0,
            true,
        );
        let initial = frame(&ctx, &mut workspace, Vec::new());
        assert_eq!(marked_terms(&initial, "Start").len(), 2);
        assert_eq!(marked_terms(&initial, "Other").len(), 2);
        frame(&ctx, &mut workspace, vec![egui::Event::Paste("X".into())]);
        let pasted = frame(&ctx, &mut workspace, Vec::new());
        assert_eq!(marked_terms(&pasted, "Start").len(), 2);
        assert_eq!(marked_terms(&pasted, "XOther").len(), 2);
        frame(&ctx, &mut workspace, vec![egui::Event::Text("Y".into())]);
        let typed = frame(&ctx, &mut workspace, Vec::new());
        assert!(marked_terms(&typed, "Start").is_empty());
        assert!(marked_terms(&typed, "XYOther").is_empty());
        assert_eq!(
            workspace.project.get(left).unwrap().text,
            "Start needle and needle"
        );
        assert_eq!(
            workspace.project.get(right).unwrap().text,
            "XYOther needle and needle"
        );
        assert_eq!(workspace.find.test_query(), "unrelated local find");
        assert_eq!(workspace.search.query, "needle");
    }

    #[test]
    fn tcsh_03_preference_defaults_off_and_persists_with_existing_settings() {
        let path = std::env::temp_dir().join(format!("scribbler-highlight-{}.json", Uuid::new_v4()));
        let mut settings = Preferences::default();
        assert!(!settings.typing_clears_search_highlights);
        settings.typing_clears_search_highlights = true;
        settings.write(&path).unwrap();
        let reloaded = Preferences::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(reloaded.typing_clears_search_highlights);
    }

    #[test]
    fn project_highlight_ranges_follow_search_modes_and_utf8_byte_offsets() {
        let text = "é Blue bluebell BLUE red";
        let whole = SearchOptions {
            mode: SearchMatch::WholeWords,
            ..SearchOptions::default()
        };
        let ranges = manuscript_highlight_ranges(text, "blue", &whole);
        assert_eq!(
            ranges.iter().map(|r| &text[r.clone()]).collect::<Vec<_>>(),
            ["Blue", "BLUE"]
        );
        let all = SearchOptions::factory();
        let ranges = manuscript_highlight_ranges(text, "blue -red", &all);
        assert_eq!(
            ranges.iter().map(|r| &text[r.clone()]).collect::<Vec<_>>(),
            ["Blue", "blue", "BLUE"]
        );
    }
}
