//! Drive summary: used space of the volume (from the drive's own counters,
//! not the sum of the files found), capacity bar, free space, and the file
//! and folder counts of the loaded snapshot.

use super::super::style::{self, CAPTION_SIZE};
use crate::app::disk_analysis_state::DiskAnalysisState;
use crate::infrastructure::windows::formatting::format_size;
use crate::ui::components::properties_window::widgets::group_digits;
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

const BAR_HEIGHT: f32 = 6.0;
const COUNT_SIZE: f32 = 15.0;

pub(super) fn render(state: &DiskAnalysisState, ui: &mut egui::Ui) {
    let colors = style::colors(ui.ctx());
    let caption = |ui: &mut egui::Ui, text: String| {
        ui.add(
            egui::Label::new(
                egui::RichText::new(text)
                    .size(CAPTION_SIZE + 0.5)
                    .color(colors.secondary),
            )
            .truncate(),
        );
    };

    if let Some(drive) = state
        .drives
        .iter()
        .find(|d| Some(d.letter) == state.drive_letter)
    {
        let used = drive.total_space.saturating_sub(drive.free_space);
        style::hero_figure(ui, &format_size(used));
        caption(
            ui,
            t!(
                "disk_analysis.of_total_used",
                total = format_size(drive.total_space)
            )
            .to_string(),
        );
        ui.add_space(8.0);
        let (bar, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), BAR_HEIGHT),
            egui::Sense::hover(),
        );
        let ratio = theme::drive_usage_ratio(drive.total_space, drive.free_space).unwrap_or(0.0);
        style::usage_bar(ui.painter(), bar, ratio);
        ui.add_space(6.0);
        caption(
            ui,
            t!(
                "disk_analysis.free_space",
                size = format_size(drive.free_space)
            )
            .to_string(),
        );
    }

    let Some(model) = state.model.as_ref() else {
        return;
    };
    ui.add_space(12.0);
    let separator = t!("properties.thousands_separator");
    let counts = [
        (model.total_files, t!("disk_analysis.col_files")),
        (model.total_folders, t!("disk_analysis.folders_label")),
    ];
    ui.columns(counts.len(), |columns| {
        for (ui, (count, label)) in columns.iter_mut().zip(counts) {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(
                egui::RichText::new(group_digits(count, &separator))
                    .size(COUNT_SIZE)
                    .strong()
                    .color(colors.text),
            );
            caption(ui, label.to_string());
        }
    });
}
