use std::time::{Duration, SystemTime};

use eframe::egui;
use scribbler::{
    progress::{Counts, Document, Goal, ResetPolicy, Scope, Unit, WritingProgress},
    project::Kind,
};

use super::{Workspace, walk};

mod draft_overrun;
mod history_csv;
mod history_review;

pub(super) use draft_overrun::DraftRecounts;
pub(super) use history_review::Review as WritingHistoryReview;

impl Workspace {
    pub(super) fn tick_session_reset(&mut self, ctx: &egui::Context, now: SystemTime) {
        self.tick_session_reset_with_notification(ctx, now, request_rollover_notification);
    }

    fn tick_session_reset_with_notification(
        &mut self,
        ctx: &egui::Context,
        now: SystemTime,
        notify_rollover: impl FnOnce(),
    ) {
        if self.startup || self.approved_close {
            return;
        }
        let Some(progress) = &mut self.project.targets else {
            return;
        };
        let changed = progress.check_session_schedule(now);
        let rolled_over = progress.take_scheduled_rollover();
        let next = progress.next_session_reset();
        if rolled_over {
            self.recalculate_session_goal(now);
            if self.project.targets.as_ref().is_some_and(|progress| {
                progress.target_options.notify
                    && progress
                        .effective_session_goal()
                        .is_some_and(|goal| goal.amount > 0)
            }) {
                notify_rollover();
            }
        }
        if changed || rolled_over {
            self.edited();
        }
        if let Some(next) = next {
            // A short upper bound also rechecks the wall clock and time zone while idle.
            let delay = next.duration_since(now).unwrap_or_default();
            ctx.request_repaint_after_for(
                delay.min(Duration::from_secs(15)),
                egui::ViewportId::ROOT,
            );
        }
    }

    fn writing_target_documents(&self) -> Vec<Document<'_>> {
        self.project
            .items
            .iter()
            .flat_map(|root| {
                let in_writing = root.kind == Kind::Draft;
                walk(std::slice::from_ref(root))
                    .into_iter()
                    .filter(|item| item.kind == Kind::Text)
                    .map(move |item| Document {
                        id: item.id,
                        text: &item.text,
                        is_in_writing: in_writing,
                        included: item.included,
                    })
            })
            .collect()
    }

    fn scoped_target_documents(&self, progress: &WritingProgress) -> Vec<Document<'_>> {
        let mut documents = self.writing_target_documents();
        let compile_group = progress.target_options.current_compile_group_only.then(|| {
            self.draft_items()
                .into_iter()
                .map(|item| item.id)
                .collect::<std::collections::HashSet<_>>()
        });
        for document in &mut documents {
            if let Some(group) = &compile_group {
                document.is_in_writing &= group.contains(&document.id);
            }
            if let Some(selection) = &self.compile_selection {
                document.included = selection.contains(&document.id);
            }
        }
        documents
    }

    fn scoped_target_statistics(
        &self,
        progress: &WritingProgress,
    ) -> scribbler::progress::Statistics {
        progress.statistics(&self.scoped_target_documents(progress))
    }

    pub(super) fn recalculate_session_goal(&mut self, now: SystemTime) -> bool {
        let Some(progress) = &self.project.targets else {
            return false;
        };
        if !progress.target_options.determined_from_deadline {
            return false;
        }
        let draft = self.scoped_target_statistics(progress).writing;
        self.project
            .targets
            .as_mut()
            .unwrap()
            .recalculate_session_goal(draft, now)
    }

    pub(super) fn open_writing_targets(&mut self, now: SystemTime) {
        if !self.show_targets && self.recalculate_session_goal(now) {
            self.edited();
        }
        self.show_targets = true;
    }

    pub(super) fn targets_dialog(&mut self, ctx: &egui::Context, interactive: bool) {
        if !self.show_targets || self.approved_close {
            self.refresh_draft_page_count(ctx, false, request_target_notification);
            self.writing_history_dialog(ctx);
            return;
        }
        let mut progress = self.project.targets.clone().unwrap_or_default();
        let now = SystemTime::now();
        let mut updated = false;
        let mut update_pages = false;
        let project_id = self.project.id;
        let mut open = self.show_targets;
        egui::Window::new("Writing Targets")
            .open(&mut open)
            .pivot(egui::Align2::RIGHT_TOP)
            .default_pos(ctx.content_rect().right_top() + egui::vec2(-16.0, 48.0))
            .interactable(interactive)
            .enabled(interactive)
            .collapsible(false)
            .show(ctx, |ui| {
                let mut recalculate = false;
                let mut only_included = progress.scope == Scope::IncludedWriting;
                if ui
                    .checkbox(&mut only_included, "Count only items included in output")
                    .changed()
                {
                    progress.scope = if only_included {
                        Scope::IncludedWriting
                    } else {
                        Scope::AllWriting
                    };
                    recalculate = true;
                }
                recalculate |= ui
                    .checkbox(
                        &mut progress.target_options.current_compile_group_only,
                        "Current Compile group only",
                    )
                    .changed();
                let statistics = self.scoped_target_statistics(&progress);
                let unit = progress.writing_goal.map_or(Unit::Words, |goal| goal.unit);
                updated |= draft_overrun::allowance_controls(
                    ui,
                    &mut progress.target_options,
                    unit,
                    project_id,
                );
                recalculate |= goal(
                    ui,
                    "Draft",
                    statistics.writing,
                    &mut progress.writing_goal,
                    Some((&progress.target_options, self.draft_page_count())),
                );
                if progress
                    .writing_goal
                    .is_some_and(|goal| goal.unit == Unit::Pages)
                {
                    update_pages = self.draft_page_status(ui);
                }
                recalculate |= deadline_settings(ui, &mut progress, now, project_id);
                updated |= ui
                    .checkbox(
                        &mut progress.count_anywhere,
                        "Count text written anywhere in the project",
                    )
                    .changed();
                let mut allow_negatives = progress.allows_negatives();
                if ui
                    .checkbox(&mut allow_negatives, "Allow negatives")
                    .changed()
                {
                    progress.set_allow_negatives(allow_negatives);
                    recalculate = true;
                }
                ui.horizontal(|ui| {
                    if ui.button("Reset Session Count").clicked() {
                        progress.reset_session_count();
                        recalculate = true;
                    }
                    if ui.button("Finish Session").clicked() {
                        progress.finish_session(now);
                        recalculate = true;
                    }
                });
                if recalculate {
                    progress.recalculate_session_goal(statistics.writing, now);
                    updated = true;
                }
                if progress.target_options.determined_from_deadline
                    && progress.can_calculate_session_goal()
                {
                    if let Some(value) = progress.effective_session_goal() {
                        ui.horizontal(|ui| {
                            ui.strong("Current session");
                            if let Some(total) = progress.current_session.counts.value(value.unit) {
                                ui.label(format!("{total} {}", unit_label(value.unit)));
                            }
                            ui.label(format!("Goal: {} {}", value.amount, unit_label(value.unit)));
                        });
                        goal_progress(ui, progress.current_session.counts, value);
                    }
                } else {
                    updated |= goal(
                        ui,
                        "Current session",
                        progress.current_session.counts,
                        &mut progress.session_goal,
                        None,
                    );
                }
                if let Some(id) = self.selected
                    && let Some(item) = self.project.get(id)
                    && let Some(&counts) = statistics.item_counts.get(&id)
                {
                    let mut item_goal = progress.item_goals.get(&id).copied();
                    if goal(ui, &item.title, counts, &mut item_goal, None) {
                        if let Some(value) = item_goal {
                            progress.item_goals.insert(id, value);
                        } else {
                            progress.item_goals.remove(&id);
                        }
                        updated = true;
                    }
                }
                if session_reset_controls(ui, &mut progress) {
                    progress.recalculate_session_goal(statistics.writing, now);
                    updated = true;
                }
                updated |= ui
                    .checkbox(&mut progress.target_options.notify, "Target notifications")
                    .changed();
                if ui.button("Writing History…").clicked() {
                    self.writing_history_review
                        .get_or_insert_with(Default::default);
                }
                if !progress.history.is_empty() {
                    ui.collapsing("Session History", |ui| {
                        for (index, session) in progress.history.iter().enumerate().rev() {
                            ui.label(format!(
                                "Session {}: {} words, {} characters",
                                index + 1,
                                session.counts.words,
                                session.counts.characters
                            ));
                        }
                    });
                }
            });
        self.show_targets = open;
        if updated {
            self.project.targets = Some(progress);
            self.edited();
            ctx.request_repaint();
        }
        self.refresh_draft_page_count(ctx, update_pages, request_target_notification);
        self.writing_history_dialog(ctx);
    }

    fn save_writing_history(
        &mut self,
        progress: &scribbler::progress::WritingProgress,
        options: &history_csv::ExportOptions,
        choose: impl FnOnce(&str) -> Option<std::path::PathBuf>,
    ) {
        if let Err(error) = history_csv::save(&self.project.title, progress, options, choose) {
            self.problem = Some(format!("Could not export Writing History. {error}"));
        }
    }
}

fn session_reset_controls(ui: &mut egui::Ui, progress: &mut WritingProgress) -> bool {
    let settings = progress.imported_session.as_ref();
    let current_policy = settings
        .and_then(|session| session.reset_policy)
        .unwrap_or(ResetPolicy::Never);
    let current_minute = settings.and_then(|session| session.reset_minute);
    let mut policy = current_policy;
    let mut minute = current_minute;
    ui.horizontal(|ui| {
        ui.label("Session reset");
        let label = |policy| match policy {
            ResetPolicy::Never => "Never",
            ResetPolicy::ProjectClose => "Project Close",
            ResetPolicy::NextDay => "Next Day Opened",
            ResetPolicy::ScheduledTime => "Scheduled Time",
        };
        egui::ComboBox::from_id_salt("session-reset-policy")
            .selected_text(label(policy))
            .show_ui(ui, |ui| {
                for choice in [
                    ResetPolicy::Never,
                    ResetPolicy::ProjectClose,
                    ResetPolicy::NextDay,
                    ResetPolicy::ScheduledTime,
                ] {
                    ui.selectable_value(&mut policy, choice, label(choice));
                }
            });
        if policy == ResetPolicy::ScheduledTime {
            if policy != current_policy {
                minute = Some(minute.filter(|minute| *minute < 1440).unwrap_or(0));
            }
            let valid = minute.filter(|minute| *minute < 1440);
            let mut hour = valid.unwrap_or(0) / 60;
            let mut minutes = valid.unwrap_or(0) % 60;
            let hour_changed = ui
                .add(
                    egui::DragValue::new(&mut hour)
                        .range(0..=23)
                        .prefix("Hour "),
                )
                .changed();
            let minute_changed = ui
                .add(
                    egui::DragValue::new(&mut minutes)
                        .range(0..=59)
                        .prefix("Minute "),
                )
                .changed();
            if hour_changed
                || minute_changed
                || (valid.is_none() && ui.button("Use midnight").clicked())
            {
                minute = Some(hour * 60 + minutes);
            }
        }
    });
    if policy == current_policy && minute == current_minute {
        return false;
    }
    progress.configure_session_reset(policy, minute, SystemTime::now());
    true
}

fn request_rollover_notification() {
    request_target_notification("A new writing session has started.".into());
}

#[cfg(target_os = "macos")]
pub(super) fn request_target_notification(message: String) {
    use std::process::{Command, Stdio};
    // Delivery is independent of saving or editing, including when permission is denied.
    let _ = std::thread::Builder::new().spawn(move || {
        let _ = Command::new("/usr/bin/osascript")
            .args([
                "-e",
                "on run argv",
                "-e",
                "display notification (item 1 of argv) with title \"Scribbler\"",
                "-e",
                "end run",
                "--",
                &message,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
}

#[cfg(not(target_os = "macos"))]
pub(super) fn request_target_notification(_: String) {}

fn deadline_settings(
    ui: &mut egui::Ui,
    progress: &mut WritingProgress,
    now: SystemTime,
    project_id: uuid::Uuid,
) -> bool {
    let mut changed = false;
    ui.collapsing("Draft Deadline", |ui| {
        let options = &mut progress.target_options;
        changed |= ui
            .checkbox(&mut options.deadline_enabled, "Enable Draft deadline")
            .changed();
        let input_id = ui.id().with(("draft-deadline-input", project_id));
        let mut input = ui
            .data_mut(|data| data.get_temp::<String>(input_id))
            .unwrap_or_else(|| {
                options
                    .deadline_date()
                    .map(|date| date.to_string())
                    .unwrap_or_default()
            });
        ui.horizontal(|ui| {
            ui.label("Deadline");
            let edit = ui.add(egui::TextEdit::singleline(&mut input).hint_text("YYYY-MM-DD"));
            if ui.button("Apply Date").clicked()
                || (edit.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)))
            {
                let valid = options.set_deadline_date(&input);
                changed |= valid;
                ui.data_mut(|data| data.insert_temp(input_id.with("invalid"), !valid));
            }
        });
        ui.data_mut(|data| data.insert_temp(input_id, input));
        if ui
            .data_mut(|data| data.get_temp(input_id.with("invalid")))
            .unwrap_or(false)
        {
            ui.colored_label(
                ui.visuals().error_fg_color,
                "Enter a valid date in YYYY-MM-DD format.",
            );
        }
        changed |= ui
            .checkbox(
                &mut options.can_write_on_deadline_date,
                "Write on deadline day",
            )
            .changed();
        let mut days = options.writing_days.clone().unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
            for (day, label) in (1..=7).zip(["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"]) {
                let mut selected = days.contains(&day);
                if ui.checkbox(&mut selected, label).changed() {
                    if selected {
                        days.push(day);
                        days.sort_unstable();
                    } else {
                        days.retain(|value| *value != day);
                    }
                    options.writing_days = Some(days.clone());
                    changed = true;
                }
            }
        });
        let can_calculate = progress.can_calculate_session_goal();
        changed |= ui
            .add_enabled(
                can_calculate,
                egui::Checkbox::new(
                    &mut progress.target_options.determined_from_deadline,
                    "Calculate session goal from deadline",
                ),
            )
            .changed();
    });
    if let Some(days) = progress.target_options.days_left(now) {
        ui.label(format!("Days Left: {days}"));
    }
    changed
}

fn unit_label(unit: Unit) -> &'static str {
    match unit {
        Unit::Words => "words",
        Unit::Characters => "characters",
        Unit::Pages => "pages",
    }
}

fn goal_progress(ui: &mut egui::Ui, counts: Counts, goal: Goal) {
    if goal.amount > 0
        && let Some(total) = counts.value(goal.unit)
    {
        let ratio = total as f32 / goal.amount as f32;
        ui.add(egui::ProgressBar::new(ratio.clamp(0.0, 1.0)));
    }
}

fn goal(
    ui: &mut egui::Ui,
    label: &str,
    counts: Counts,
    goal: &mut Option<Goal>,
    draft: Option<(&scribbler::progress::TargetOptions, Option<u64>)>,
) -> bool {
    ui.push_id(label, |ui| {
        let mut value = goal.unwrap_or(Goal {
            amount: 0,
            unit: Unit::Words,
        });
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.strong(label);
            if value.unit == Unit::Pages {
                if let Some(total) = draft.and_then(|(_, pages)| pages) {
                    ui.label(format!("{total} pages"));
                } else {
                    ui.label("Page count unavailable");
                }
            } else if let Some(total) = counts.value(value.unit) {
                ui.label(format!("{} {}", total, unit_label(value.unit)));
            }
            changed |= ui
                .add(
                    egui::DragValue::new(&mut value.amount)
                        .range(0..=1_000_000_000)
                        .clamp_existing_to_range(false)
                        .prefix("Goal: "),
                )
                .changed();
            egui::ComboBox::from_id_salt("unit")
                .selected_text(unit_label(value.unit))
                .show_ui(ui, |ui| {
                    changed |= ui
                        .selectable_value(&mut value.unit, Unit::Words, "Words")
                        .changed();
                    changed |= ui
                        .selectable_value(&mut value.unit, Unit::Characters, "Characters")
                        .changed();
                    if draft.is_some() {
                        changed |= ui
                            .selectable_value(&mut value.unit, Unit::Pages, "Pages")
                            .changed();
                    }
                });
        });
        if let Some((options, pages)) = draft {
            let count = if value.unit == Unit::Pages {
                pages
            } else {
                counts.value(value.unit).map(|count| count.max(0) as u64)
            };
            if let Some(count) = count.filter(|_| value.unit == Unit::Pages || value.amount > 0) {
                let size = egui::vec2(ui.available_width().max(64.0), 14.0);
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                draft_overrun::draw_progress(
                    ui,
                    rect,
                    draft_overrun::primary_fraction(count, value.amount),
                    draft_overrun::panel_overrun(value, options, count),
                );
            }
        } else {
            goal_progress(ui, counts, value);
        }
        if changed {
            *goal = Some(value);
        }
        changed
    })
    .inner
}

#[cfg(test)]
mod tests;
