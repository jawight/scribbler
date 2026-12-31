use eframe::egui::{self, Align2, FontId, Margin, Pos2, text_edit::TextEditOutput};
use scribbler::preferences::LineNumberSettings;

const LABEL_GAP: f32 = 8.0;

pub(super) fn commands(ui: &mut egui::Ui, settings: &mut LineNumberSettings, available: bool) {
    ui.add_enabled(
        available,
        egui::Checkbox::new(&mut settings.enabled, "Show Line Numbers"),
    );
    let mut every_fifth = settings.interval == 5;
    if ui
        .add_enabled(
            available && settings.enabled,
            egui::Checkbox::new(&mut every_fifth, "Only Count Every Fifth Line"),
        )
        .changed()
    {
        settings.interval = if every_fifth { 5 } else { 1 };
    }
}

pub(super) struct Gutter {
    font: FontId,
    margin: Margin,
    interval: usize,
}

impl Gutter {
    pub(super) fn new(ui: &egui::Ui, text: &str, settings: LineNumberSettings) -> Self {
        let font = egui::TextStyle::Small.resolve(ui.style());
        let paragraph_limit = text.bytes().filter(|&byte| byte == b'\n').count() + 1;
        let digits = "8".repeat(paragraph_limit.ilog10() as usize + 1);
        let width = ui.fonts_mut(|fonts| {
            fonts
                .layout_no_wrap(digits, font.clone(), ui.visuals().weak_text_color())
                .size()
                .x
        });
        let margin = Margin {
            left: (width + LABEL_GAP + 4.0).ceil() as i8,
            ..Margin::ZERO
        };
        Self {
            font,
            margin,
            interval: settings.interval.max(1) as usize,
        }
    }

    pub(super) fn margin(&self) -> Margin {
        self.margin
    }

    pub(super) fn paint(
        &self,
        ui: &egui::Ui,
        text: &str,
        soft_breaks: &[usize],
        output: &TextEditOutput,
    ) {
        if output.response.has_focus()
            && let Some(selection) = output.cursor_range
        {
            ui.ctx().accesskit_node_builder(output.response.id, |node| {
                let paragraph = 1 + text
                    .char_indices()
                    .take(selection.primary.index)
                    .filter(|&(offset, character)| {
                        is_paragraph_break(offset, character, soft_breaks)
                    })
                    .count();
                node.set_description(format!("Paragraph {paragraph}"));
            });
        }
        let x = output.text_clip_rect.left() - LABEL_GAP;
        let clip = ui.clip_rect().intersect(output.response.rect);
        for (number, row) in labels(text, soft_breaks, &output.galley, self.interval) {
            let y = row.pos.y + output.galley_pos.y;
            if y > clip.bottom() {
                break;
            }
            if y + row.size.y >= clip.top() {
                ui.painter().with_clip_rect(clip).text(
                    Pos2::new(x, y),
                    Align2::RIGHT_TOP,
                    number,
                    self.font.clone(),
                    ui.visuals().weak_text_color(),
                );
            }
        }
    }
}

fn labels<'a>(
    text: &'a str,
    soft_breaks: &'a [usize],
    galley: &'a egui::Galley,
    interval: usize,
) -> impl Iterator<Item = (usize, &'a egui::epaint::text::PlacedRow)> {
    let mut breaks = text.match_indices('\n');
    let mut paragraph = 1_usize;
    let mut starts_paragraph = true;
    galley.rows.iter().filter_map(move |row| {
        let label = (starts_paragraph && (paragraph == 1 || paragraph.is_multiple_of(interval)))
            .then_some((paragraph, row));
        starts_paragraph = row.ends_with_newline
            && breaks
                .next()
                .is_some_and(|(offset, _)| is_paragraph_break(offset, '\n', soft_breaks));
        paragraph += usize::from(starts_paragraph);
        label
    })
}

fn is_paragraph_break(offset: usize, character: char, soft_breaks: &[usize]) -> bool {
    character == '\n' && soft_breaks.binary_search(&offset).is_err()
}

#[cfg(test)]
mod tests;
