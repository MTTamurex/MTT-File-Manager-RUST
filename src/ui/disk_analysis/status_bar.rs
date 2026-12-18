//! Bottom status bar: diagnostic facts of the loaded snapshot that are not
//! shown anywhere else in the window.

use super::style::{self, CAPTION_SIZE};
use crate::app::disk_analysis_state::DiskAnalysisState;
use eframe::egui;
use rust_i18n::t;

const HEIGHT: f32 = 26.0;

pub(super) fn render(state: &DiskAnalysisState, ui: &mut egui::Ui) {
    let (fill, _) = crate::ui::theme::viewer_bar_colors(ui.ctx());
    let panel = egui::Panel::bottom(egui::Id::new("disk_analysis_footer"))
        .show_separator_line(false)
        .resizable(false)
        .exact_size(HEIGHT)
        .frame(
            egui::Frame::NONE
                .fill(fill)
                .inner_margin(egui::Margin::symmetric(14, 0)),
        )
        .show(ui, |ui| {
            let Some(model) = state.model.as_ref() else {
                return;
            };
            let colors = style::colors(ui.ctx());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!(
                        "{}: {}",
                        t!("disk_analysis.deepest_path"),
                        model.deepest_path
                    ))
                    .size(CAPTION_SIZE)
                    .color(colors.secondary),
                );
            });
        });
    let rect = panel.response.rect;
    style::hline(ui.painter(), rect.x_range(), rect.top() + 0.5, ui.ctx());
}
