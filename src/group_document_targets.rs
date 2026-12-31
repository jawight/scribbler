use super::egui;
use super::{Item, Kind, Workspace, scrivenings, walk};
use scribbler::{
    progress::{
        Counts, DocumentTarget, DocumentTargetCrossing, DocumentTargetProgress, DocumentTargetUnit,
    },
    project::Project,
};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct Total {
    pub unit: DocumentTargetUnit,
    pub goal: u128,
    pub minimum: u128,
    pub allowance: u128,
    pub count: u128,
    pub notify: bool,
    pub show_allowance: bool,
    pub show_overrun: bool,
}

impl Total {
    pub fn draw(&self, ui: &mut egui::Ui) {
        if let Some(progress) = DocumentTargetProgress::measure(
            self.count,
            self.goal,
            self.minimum,
            self.allowance,
            self.show_allowance,
            self.show_overrun,
        ) {
            let count = if progress.below_minimum {
                format!("({})", self.count)
            } else {
                self.count.to_string()
            };
            ui.label(format!("{count} / {} {}", self.goal, self.unit.label()));
            super::document_target_view::draw_progress(ui, progress).on_hover_text(format!(
                "Minimum {} · Allowance {}",
                self.minimum, self.allowance
            ));
        }
    }

    pub fn notification(&self, current: &Self) -> Option<String> {
        if !self.notify
            || (self.goal, self.unit, self.minimum, self.allowance)
                != (
                    current.goal,
                    current.unit,
                    current.minimum,
                    current.allowance,
                )
        {
            return None;
        }
        DocumentTargetCrossing::between(
            self.count,
            current.count,
            self.goal,
            self.minimum,
            self.allowance,
        )
        .map(|(outcome, threshold)| {
            format!("{} ({threshold} {})", outcome.label(), self.unit.label())
        })
    }
}

pub(super) fn eligible(item: &Item) -> bool {
    matches!(item.kind, Kind::Draft | Kind::Folder | Kind::Text)
        && item.external_media.is_none()
        && (item.attachments.is_empty() || !item.text.is_empty())
}

pub(super) fn target(project: &Project, id: Uuid) -> DocumentTarget {
    project
        .targets
        .as_ref()
        .map_or_else(DocumentTarget::default, |progress| {
            progress.document_target(id)
        })
}

pub(super) fn ratio(count: u128, goal: u128, show_overrun: bool) -> f64 {
    if goal == 0 {
        return 0.0;
    }
    let count = if show_overrun { count } else { count.min(goal) };
    count as f64 / goal as f64
}

fn aggregate<'a>(project: &Project, members: impl Iterator<Item = &'a Item>) -> Total {
    use DocumentTargetUnit::{Characters, Words};

    let mut totals = [Total::default(), Total::default()];
    let mut votes = [0usize; 2];
    for item in members {
        let target = target(project, item.id);
        if target.goal > 0 {
            votes[usize::from(target.unit == Characters)] += 1;
        }
        let counts = Counts::from_text(&item.text);
        for (unit, total) in [Words, Characters].into_iter().zip(&mut totals) {
            total.unit = unit;
            let convert = |value| {
                let value = u128::from(value);
                match (target.unit, unit) {
                    (Words, Characters) => value * 6,
                    (Characters, Words) => value / 6,
                    _ => value,
                }
            };
            total.goal += convert(target.goal);
            total.minimum += convert(target.minimum);
            total.allowance += convert(target.allowance);
            total.count += u128::from(unit.count(counts));
        }
    }
    let [words, characters] = totals;
    if votes[1] > votes[0] {
        characters
    } else {
        words
    }
}

pub(super) fn outline_total(project: &Project, row: &Item, compile_only: bool) -> Total {
    if row.children.is_empty() {
        let target = target(project, row.id);
        return Total {
            unit: target.unit,
            goal: target.goal.into(),
            count: target.unit.count(Counts::from_text(&row.text)).into(),
            ..Total::default()
        };
    }
    let own = (!compile_only || row.included).then_some(row);
    if compile_only {
        aggregate(
            project,
            own.into_iter()
                .chain(Workspace::compile_descendants(row).filter(|item| item.included)),
        )
    } else {
        aggregate(project, own.into_iter().chain(walk(&row.children)))
    }
}

pub(super) fn session_total(
    project: &Project,
    sections: &[scrivenings::Section],
    first_selected: Option<Uuid>,
) -> Total {
    let mut total = aggregate(
        project,
        sections
            .iter()
            .filter_map(|section| project.get(section.id)),
    );
    if let Some(id) = first_selected.filter(|id| project.get(*id).is_some()) {
        let settings = target(project, id);
        total.notify = total.goal > 0 && settings.notify;
        total.show_allowance = settings.show_allowance;
        total.show_overrun = settings.show_overrun;
    }
    total
}

#[cfg(test)]
mod tests;
