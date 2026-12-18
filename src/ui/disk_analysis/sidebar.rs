//! Left sidebar of the disk analyzer: drives, drive summary and the
//! file-type breakdown.

mod donut;
mod drives;
mod summary;

use super::style;
use crate::app::disk_analysis_state::DiskAnalysisState;
use crate::ui::components::settings_ui::SettingsIcon;
use eframe::egui;
use rust_i18n::t;

const SECTION_GAP: f32 = 14.0;

pub(super) fn render_sidebar(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    ui.add_space(2.0);
    style::section_title(ui, Some(SettingsIcon::Drive), &t!("disk_analysis.drives"));
    ui.add_space(6.0);
    drives::render(state, ui);

    divider(ui);
    style::section_title(ui, None, &t!("disk_analysis.drive_summary"));
    ui.add_space(6.0);
    summary::render(state, ui);

    if state.model.is_some() {
        divider(ui);
        style::section_title(ui, None, &t!("disk_analysis.file_type_breakdown"));
        ui.add_space(6.0);
        donut::render(state, ui);
    }
}

fn divider(ui: &mut egui::Ui) {
    ui.add_space(SECTION_GAP);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    style::hline(ui.painter(), rect.x_range(), rect.center().y, ui.ctx());
    ui.add_space(SECTION_GAP - 2.0);
}
