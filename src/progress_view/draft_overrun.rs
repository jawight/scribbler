use std::{io, sync::mpsc, thread, time::Duration};

use eframe::egui;
use scribbler::compile::{CompileSection, CompileSectionRole};
use scribbler::progress::{Goal, Scope, TargetOptions, Unit};
use uuid::Uuid;

use super::{Workspace, unit_label};

#[derive(Default)]
pub(crate) struct DraftRecounts {
    text: Option<(DraftBaseline, u64)>,
    pages: DraftPages,
}

#[derive(Default)]
pub(super) struct DraftPages {
    active: bool,
    count: Option<u64>,
    pending: Option<PageMeasurement>,
    error: Option<String>,
}

struct PageMeasurement {
    explicit: bool,
    result: mpsc::Receiver<io::Result<u64>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct DraftBaseline {
    project: Uuid,
    goal: Goal,
    scope: Scope,
    compile_group: Option<Option<Uuid>>,
    show_overrun: bool,
    allowance: u64,
    notify: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Crossing {
    Reached,
    Under,
    Overrun,
    WithinRange,
}

impl Crossing {
    fn message(self, count: u64, unit: Unit) -> String {
        let message = match self {
            Self::Reached => "Draft goal reached",
            Self::Under => "Draft is under goal",
            Self::Overrun => "Draft overrun",
            Self::WithinRange => "Draft is back within range",
        };
        format!("{message}. {count} {}.", unit_label(unit))
    }
}

fn crossing(goal: Goal, options: &TargetOptions, before: u64, after: u64) -> Option<Crossing> {
    if !options.notify || goal.amount == 0 {
        return None;
    }
    if before < goal.amount && after >= goal.amount {
        return Some(Crossing::Reached);
    }
    if before >= goal.amount && after < goal.amount {
        return Some(Crossing::Under);
    }
    if options.show_overrun {
        let threshold = panel_threshold(goal, options);
        if u128::from(before) <= threshold && u128::from(after) > threshold {
            return Some(Crossing::Overrun);
        }
        if u128::from(before) > threshold && u128::from(after) <= threshold {
            return Some(Crossing::WithinRange);
        }
    }
    None
}

fn panel_threshold(goal: Goal, options: &TargetOptions) -> u128 {
    u128::from(goal.amount) + u128::from(options.overrun)
}

fn excess_fraction(count: u128, threshold: u128) -> Option<f32> {
    (count > threshold).then(|| ((count - threshold) as f64 / threshold as f64).min(1.0) as f32)
}

pub(super) fn panel_overrun(goal: Goal, options: &TargetOptions, count: u64) -> Option<f32> {
    if goal.amount == 0 || !options.show_overrun {
        return None;
    }
    excess_fraction(u128::from(count), panel_threshold(goal, options))
}

fn toolbar_overrun(goal: Goal, options: &TargetOptions, count: u64) -> Option<f32> {
    if goal.amount == 0 || goal.unit == Unit::Pages || !options.show_overrun {
        return None;
    }
    excess_fraction(u128::from(count) * 100, u128::from(goal.amount) * 101)
}

pub(super) fn allowance_controls(
    ui: &mut egui::Ui,
    options: &mut TargetOptions,
    unit: Unit,
    project: Uuid,
) -> bool {
    let mut changed = ui
        .checkbox(&mut options.show_overrun, "Show Overrun")
        .changed();
    let id = ui.id().with(("draft-allowance", project));
    let mut input = if options.show_overrun {
        ui.data_mut(|data| data.get_temp::<String>(id))
            .unwrap_or_else(|| options.overrun.to_string())
    } else {
        ui.data_mut(|data| data.remove::<bool>(id.with("invalid")));
        options.overrun.to_string()
    };
    ui.add_enabled_ui(options.show_overrun, |ui| {
        ui.horizontal(|ui| {
            ui.label(format!("Allowance ({})", unit_label(unit)));
            let edit = ui.add(
                egui::TextEdit::singleline(&mut input)
                    .id(id.with("edit"))
                    .desired_width(150.0),
            );
            let apply = ui.button("Apply Allowance").clicked()
                || (edit.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)));
            if options.show_overrun && apply {
                let valid = apply_allowance(options, &input);
                changed |= valid;
                ui.data_mut(|data| data.insert_temp(id.with("invalid"), !valid));
            }
        });
        if ui
            .data_mut(|data| data.get_temp(id.with("invalid")))
            .unwrap_or(false)
        {
            ui.colored_label(
                ui.visuals().error_fg_color,
                "Enter a nonnegative whole number up to 18,446,744,073,709,551,615.",
            );
        }
    });
    ui.data_mut(|data| data.insert_temp(id, input));
    changed
}

fn apply_allowance(options: &mut TargetOptions, input: &str) -> bool {
    match input.trim().parse::<u64>() {
        Ok(allowance) => {
            options.overrun = allowance;
            true
        }
        Err(_) => false,
    }
}

impl Workspace {
    fn draft_baseline(&self, goal: Goal) -> Option<DraftBaseline> {
        let progress = self.project.targets.as_ref()?;
        Some(DraftBaseline {
            project: self.project.id,
            goal,
            scope: progress.scope,
            compile_group: progress
                .target_options
                .current_compile_group_only
                .then_some(self.compile_settings.scope),
            show_overrun: progress.target_options.show_overrun,
            allowance: progress.target_options.overrun,
            notify: progress.target_options.notify,
        })
    }

    fn text_baseline(&self) -> Option<DraftBaseline> {
        let goal = self
            .project
            .targets
            .as_ref()?
            .writing_goal
            .filter(|goal| goal.amount > 0 && goal.unit != Unit::Pages)?;
        self.draft_baseline(goal)
    }

    pub(crate) fn prepare_draft_text_count(&mut self, ctx: &egui::Context) {
        if self.text_baseline() != self.draft_recounts.text.map(|(baseline, _)| baseline) {
            self.recount_text_targets(ctx);
        }
    }

    pub(crate) fn recount_text_targets(&mut self, ctx: &egui::Context) {
        self.recount_text_targets_with_notification(ctx, super::request_target_notification);
    }

    fn recount_text_targets_with_notification(
        &mut self,
        ctx: &egui::Context,
        notify: impl FnOnce(String),
    ) {
        let recount = self.project.targets.as_ref().and_then(|progress| {
            let baseline = self.text_baseline()?;
            let total = self
                .scoped_target_statistics(progress)
                .writing
                .value(baseline.goal.unit)?;
            Some((baseline, total.max(0) as u64))
        });
        let previous = std::mem::replace(&mut self.draft_recounts.text, recount);
        if let (Some((old, before)), Some((new, after))) = (previous, recount)
            && before != after
        {
            ctx.request_repaint();
            if old == new {
                self.notify_draft_crossing(new.goal, before, after, notify);
            }
        }
    }

    fn notify_draft_crossing(
        &self,
        goal: Goal,
        before: u64,
        after: u64,
        notify: impl FnOnce(String),
    ) {
        if let Some(progress) = &self.project.targets
            && let Some(event) = crossing(goal, &progress.target_options, before, after)
        {
            notify(event.message(after, goal.unit));
        }
    }

    pub(super) fn draft_page_count(&self) -> Option<u64> {
        self.draft_recounts.pages.count
    }

    pub(super) fn draft_page_status(&self, ui: &mut egui::Ui) -> bool {
        let pages = &self.draft_recounts.pages;
        let busy = pages.pending.is_some();
        let update = ui
            .horizontal(|ui| {
                let update = ui.add_enabled(!busy, egui::Button::new("Update")).clicked();
                if busy {
                    ui.spinner();
                    ui.label("Measuring Draft pages…");
                }
                update
            })
            .inner;
        if let Some(error) = &pages.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        update
    }

    pub(super) fn refresh_draft_page_count(
        &mut self,
        ctx: &egui::Context,
        explicit: bool,
        notify: impl FnOnce(String),
    ) {
        let goal = self
            .project
            .targets
            .as_ref()
            .and_then(|progress| progress.writing_goal)
            .filter(|goal| goal.unit == Unit::Pages);
        let pages = &mut self.draft_recounts.pages;
        if !self.show_targets || self.approved_close || goal.is_none() {
            pages.active = false;
            pages.pending = None;
            pages.error = None;
            return;
        }
        let entering = !std::mem::replace(&mut pages.active, true);
        if let Some(pending) = &pages.pending {
            match pending.result.try_recv() {
                Ok(result) => {
                    let explicit = pending.explicit;
                    pages.pending = None;
                    self.finish_draft_page_measurement(result, explicit, goal.unwrap(), notify);
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    pages.pending = None;
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
            }
        } else if entering || explicit {
            self.start_draft_page_measurement(ctx, explicit && !entering);
        }
    }

    fn finish_draft_page_measurement(
        &mut self,
        result: io::Result<u64>,
        explicit: bool,
        goal: Goal,
        notify: impl FnOnce(String),
    ) {
        let pages = &mut self.draft_recounts.pages;
        match result {
            Ok(count) => {
                pages.error = None;
                if let Some(before) = pages.count.replace(count)
                    && explicit
                {
                    self.notify_draft_crossing(goal, before, count, notify);
                }
            }
            Err(error) => {
                pages.error = Some(format!(
                    "Could not measure Draft pages. {error} Check Compile settings and click Update to retry."
                ));
            }
        }
    }

    fn start_draft_page_measurement(&mut self, ctx: &egui::Context, explicit: bool) {
        let (text, footnotes, formats, layout) = self.draft_page_material();
        let (send, result) = mpsc::channel();
        let wake = ctx.clone();
        let worker = thread::Builder::new()
            .name("draft-page-measurement".into())
            .spawn(move || {
                let count =
                    scribbler::print::count_compiled_pages(&text, &footnotes, &formats, &layout);
                let _ = send.send(count);
                wake.request_repaint();
            });
        match worker {
            Ok(_) => {
                self.draft_recounts.pages.error = None;
                self.draft_recounts.pages.pending = Some(PageMeasurement { explicit, result });
            }
            Err(error) => {
                self.draft_recounts.pages.error = Some(format!(
                    "Could not start Draft page measurement. {error} Click Update to retry."
                ));
            }
        }
        ctx.request_repaint();
    }

    fn draft_page_material(
        &self,
    ) -> (
        String,
        Vec<scribbler::print::Footnote>,
        Vec<scribbler::rich_text::FormatSpan>,
        scribbler::print::PageLayout,
    ) {
        let group_only = self
            .project
            .targets
            .as_ref()
            .is_some_and(|progress| progress.target_options.current_compile_group_only);
        let scope = if group_only {
            self.compile_settings.scope
        } else {
            None
        };
        let settings = self
            .compile_settings
            .for_draft_page_measurement()
            .with_project_path(self.path.as_deref());
        let layout = self.compile_settings.resolved_page_layout(&self.project);
        let items: Vec<_> = self
            .draft_items_in(scope)
            .into_iter()
            .filter(|item| settings.inclusion.accepts(item.included))
            .map(|item| CompileSection {
                item,
                role: CompileSectionRole::MainText,
            })
            .collect();
        let title = self.compile_title_fallback();
        let mut renderer = settings.renderer_with_author_defaults(
            &self.project,
            &title,
            Some(&self.preferences.author),
        );
        let text = renderer.render_sections(&items).join("\n");
        (
            text,
            renderer.page_footnotes().to_vec(),
            renderer.page_formats().to_vec(),
            layout,
        )
    }

    pub(crate) fn draft_toolbar_progress(&self, ui: &mut egui::Ui) {
        if !self.show_toolbar_progress {
            return;
        }
        let Some(progress) = &self.project.targets else {
            return;
        };
        let draft = self.draft_recounts.text.and_then(|(baseline, count)| {
            toolbar_indicator(baseline.goal, count as i64, Some(&progress.target_options))
        });
        let session = progress.effective_session_goal().and_then(|goal| {
            toolbar_indicator(
                goal,
                progress.current_session.counts.value(goal.unit)?,
                None,
            )
        });
        let slots = toolbar_slots(draft, session);
        if slots == [None, None] {
            return;
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for (label, value) in ["Draft", "Session"].into_iter().zip(slots) {
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(88.0, 6.0), egui::Sense::hover());
                if let Some((primary, secondary)) = value {
                    let label = if session.is_none() { "Draft" } else { label };
                    draw_progress(ui, rect, primary, secondary);
                    response.on_hover_text(label);
                }
            }
        });
    }
}

type Indicator = (f32, Option<f32>);

fn toolbar_slots(draft: Option<Indicator>, session: Option<Indicator>) -> [Option<Indicator>; 2] {
    [draft.filter(|_| session.is_some()), session.or(draft)]
}

fn toolbar_indicator(goal: Goal, count: i64, options: Option<&TargetOptions>) -> Option<Indicator> {
    if goal.amount == 0 || goal.unit == Unit::Pages {
        return None;
    }
    Some((
        primary_fraction(count.max(0) as u64, goal.amount),
        options.and_then(|options| toolbar_overrun(goal, options, count.max(0) as u64)),
    ))
}

pub(super) fn primary_fraction(count: u64, goal: u64) -> f32 {
    if goal == 0 {
        0.0
    } else {
        (count as f64 / goal as f64).min(1.0) as f32
    }
}

pub(super) fn draw_progress(ui: &egui::Ui, rect: egui::Rect, primary: f32, secondary: Option<f32>) {
    let fill = |fraction| {
        egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() * fraction, rect.height()))
    };
    ui.painter()
        .rect_filled(rect, 3.0, ui.visuals().widgets.inactive.bg_fill);
    if primary > 0.0 {
        ui.painter()
            .rect_filled(fill(primary), 3.0, ui.visuals().selection.bg_fill);
    }
    if let Some(secondary) = secondary {
        let fill = fill(secondary);
        ui.painter()
            .rect_filled(fill, 3.0, ui.visuals().warn_fg_color);
    }
}

#[cfg(test)]
mod tests;
