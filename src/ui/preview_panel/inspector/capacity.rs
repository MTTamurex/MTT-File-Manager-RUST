//! Used space of a drive or of all fixed drives: figure, usage bar in the
//! drive usage colours chosen in Appearance, percentage and total.

use super::summary;
use crate::infrastructure::windows::format_size;
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

const BAR_HEIGHT: f32 = 6.0;

/// Used and total space, and the free space line for a single drive.
pub(crate) fn render(ui: &mut egui::Ui, used: u64, total: u64, free: Option<u64>) {
    summary::hero(ui, &format_size(used), &t!("inspector.used"));
    let ratio = used_ratio(used, total);
    ui.add_space(8.0);
    usage_bar(ui, ratio);
    ui.add_space(6.0);
    summary::note_pair(
        ui,
        &t!("inspector.percent_used", percent = percent_text(ratio)),
        &t!("inspector.total", size = format_size(total)),
    );
    if let Some(free) = free {
        ui.add_space(2.0);
        summary::note(ui, &t!("inspector.free", size = format_size(free)));
    }
}

fn used_ratio(used: u64, total: u64) -> f32 {
    theme::drive_usage_ratio(total, total.saturating_sub(used)).unwrap_or(0.0)
}

fn percent_text(ratio: f32) -> String {
    format!("{:.1}%", ratio * 100.0)
}

fn usage_bar(ui: &mut egui::Ui, ratio: f32) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), BAR_HEIGHT),
        egui::Sense::hover(),
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    let radius = BAR_HEIGHT / 2.0;
    let painter = ui.painter();
    painter.rect_filled(rect, radius, theme::drive_usage_background_color(ui.ctx()));
    if ratio > 0.0 {
        let filled = egui::Rect::from_min_size(
            rect.min,
            egui::vec2((rect.width() * ratio).max(BAR_HEIGHT), BAR_HEIGHT),
        );
        painter.rect_filled(filled, radius, theme::drive_usage_color(ui.ctx(), ratio));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratio_and_percentage_come_from_used_and_total() {
        assert_eq!(used_ratio(0, 0), 0.0);
        assert!((used_ratio(708, 1000) - 0.708).abs() < 1e-6);
        assert_eq!(used_ratio(2000, 1000), 1.0);
        assert_eq!(percent_text(0.708), "70.8%");
    }
}
