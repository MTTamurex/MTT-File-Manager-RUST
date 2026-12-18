//! File-type legend directly under the treemap: colour, name and share of
//! every category present under the active metric.

use super::style::{self, CAPTION_SIZE};
use super::{category_color, category_label};
use crate::app::disk_analysis_model::FileCategory;
use crate::app::disk_analysis_state::DiskAnalysisState;
use eframe::egui;

const DOT_SIZE: f32 = 8.0;

pub(super) fn render(state: &DiskAnalysisState, ui: &mut egui::Ui) {
    let Some(model) = state.model.as_ref() else {
        return;
    };
    let colors = style::colors(ui.ctx());
    let dark = ui.visuals().dark_mode;
    let totals = model.category_totals.slice_for(state.metric);
    let total = totals.iter().sum::<u64>().max(1);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(14.0, 4.0);
        for category in FileCategory::ALL {
            let bytes = totals[category.index()];
            if bytes == 0 {
                continue;
            }
            let percent = (bytes as f64 / total as f64) * 100.0;
            // One unit per entry so wrapping never separates dot, name and share.
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                ui.horizontal(|ui| {
                    let (dot, _) =
                        ui.allocate_exact_size(egui::Vec2::splat(DOT_SIZE), egui::Sense::hover());
                    ui.painter()
                        .rect_filled(dot, 2.0, category_color(category, dark));
                    ui.label(
                        egui::RichText::new(category_label(category))
                            .size(CAPTION_SIZE + 0.5)
                            .color(colors.text),
                    );
                    ui.label(
                        egui::RichText::new(format!("{percent:.0}%"))
                            .size(CAPTION_SIZE + 0.5)
                            .color(colors.secondary),
                    );
                });
            });
        }
    });
}
