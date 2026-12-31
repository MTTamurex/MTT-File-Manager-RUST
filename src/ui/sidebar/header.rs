//! Shared geometry for the This PC and vertical tabs headers.
use eframe::egui;

pub(crate) const FONT: egui::FontId = egui::FontId::proportional(12.0);

pub(crate) fn allocate(ui: &mut egui::Ui, sense: egui::Sense) -> (egui::Rect, egui::Response) {
    ui.add_space(10.0);
    let row = ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), sense);
    ui.add_space(4.0);
    row
}
