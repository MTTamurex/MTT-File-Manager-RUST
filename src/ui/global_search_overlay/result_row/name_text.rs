//! The result name, truncated to its width, with the matched parts marked.

use crate::ui::components::settings_ui;
use crate::ui::theme;
use eframe::egui::{self, text::LayoutJob, FontId, Galley, Stroke, TextFormat};
use std::ops::Range;
use std::sync::Arc;

/// The ellipsis `truncate_text_for_column` appends.
const ELLIPSIS: &str = "...";

pub(super) fn layout(
    ui: &egui::Ui,
    name: &str,
    ranges: &[Range<usize>],
    max_width: f32,
    font: &FontId,
    selected: bool,
) -> Arc<Galley> {
    let display = crate::ui::views::list_view::truncate_text_for_column(name, max_width, font, ui);
    let visible = if display == name {
        name.len()
    } else {
        display.len().saturating_sub(ELLIPSIS.len())
    };
    let (plain, marked) = formats(ui, font, selected);
    ui.painter()
        .layout_job(job(&display, &clip(ranges, visible), plain, marked))
}

fn formats(ui: &egui::Ui, font: &FontId, selected: bool) -> (TextFormat, TextFormat) {
    let colors = theme::settings_colors(ui.ctx());
    if selected {
        // Selection colors vary by theme: mark with an underline in the
        // selection's own text color, which always contrasts with it.
        let color = theme::selection_text_color(ui.ctx());
        let plain = TextFormat::simple(font.clone(), color);
        let marked = TextFormat {
            underline: Stroke::new(1.0, color),
            ..plain.clone()
        };
        return (plain, marked);
    }
    let plain = TextFormat::simple(font.clone(), colors.text);
    let marked = TextFormat {
        color: colors.accent,
        background: settings_ui::accent_tint(ui.ctx()),
        ..plain.clone()
    };
    (plain, marked)
}

/// Ranges inside the first `visible` bytes, which end on a char boundary.
fn clip(ranges: &[Range<usize>], visible: usize) -> Vec<Range<usize>> {
    ranges
        .iter()
        .filter(|range| range.start < visible)
        .map(|range| range.start..range.end.min(visible))
        .filter(|range| !range.is_empty())
        .collect()
}

fn job(text: &str, ranges: &[Range<usize>], plain: TextFormat, marked: TextFormat) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut position = 0;
    for range in ranges {
        if range.start < position
            || !text.is_char_boundary(range.start)
            || !text.is_char_boundary(range.end)
        {
            continue;
        }
        job.append(&text[position..range.start], 0.0, plain.clone());
        job.append(&text[range.clone()], 0.0, marked.clone());
        position = range.end;
    }
    job.append(&text[position..], 0.0, plain);
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_stop_at_the_ellipsis() {
        assert_eq!(clip(&[0..4, 6..12, 20..24], 10), [0..4, 6..10]);
    }

    #[test]
    fn job_keeps_the_whole_text_in_order() {
        let font = FontId::proportional(13.0);
        let plain = TextFormat::simple(font.clone(), egui::Color32::WHITE);
        let marked = TextFormat::simple(font, egui::Color32::RED);
        let job = job("Show Name.mkv", &[0..4, 5..9], plain, marked);
        assert_eq!(job.text, "Show Name.mkv");
        let marked_text: Vec<_> = job
            .sections
            .iter()
            .filter(|section| section.format.color == egui::Color32::RED)
            .map(|section| &job.text[section.byte_range.start.0..section.byte_range.end.0])
            .collect();
        assert_eq!(marked_text, ["Show", "Name"]);
    }
}
