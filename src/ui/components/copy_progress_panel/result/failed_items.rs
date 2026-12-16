use super::super::{display_paths, presentation::filename_label};
use crate::ui::theme;
use eframe::egui::{self, RichText, Ui};
use mtt_copy_engine::ItemFailure;

pub(super) fn show(ui: &mut Ui, items: &[ItemFailure]) {
    let colors = theme::settings_colors(ui.ctx());
    egui::Frame::new()
        .fill(colors.control)
        .corner_radius(6.)
        .inner_margin(8)
        .show(ui, |ui| {
            let line = ui.text_style_height(&egui::TextStyle::Body).ceil();
            let spacing = ui.spacing().item_spacing.y;
            let row = 2. * line + spacing;
            egui::ScrollArea::vertical()
                .id_salt("failed_items")
                .max_height(3. * row + 2. * spacing)
                .min_scrolled_height(row)
                .auto_shrink([false, true])
                .show_rows(ui, row, items.len(), |ui, range| {
                    let size = egui::vec2(ui.available_width(), line);
                    for item in &items[range] {
                        let path = &item.path;
                        let name = path
                            .file_name()
                            .unwrap_or(path.as_os_str())
                            .to_string_lossy();
                        ui.add_sized(
                            size,
                            filename_label(RichText::new(name).strong()).halign(egui::Align::Min),
                        )
                        .on_hover_text(display_paths::text(&path.to_string_lossy()));
                        let reason = RichText::new(&item.reason).color(colors.secondary);
                        ui.add_sized(
                            size,
                            egui::Label::new(reason).truncate().halign(egui::Align::Min),
                        );
                    }
                });
        });
}
