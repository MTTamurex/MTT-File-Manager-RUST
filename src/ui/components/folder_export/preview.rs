//! Collapsible preview of the report's header. It shows only what the real
//! renderer writes before the first item, so no item is read for it.
use super::chrome::{CONTROL_RADIUS, SECONDARY_SIZE};
use super::*;
use crate::ui::components::settings_ui::{self as kit, SettingsIcon};
use crate::ui::theme;
use egui::RichText;

pub(super) fn render(ui: &mut egui::Ui, options: &Options) {
    let colors = theme::settings_colors(ui.ctx());
    let id = ui.make_persistent_id("export_preview");
    egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true)
        .show_header(ui, |ui| {
            let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(16.0), egui::Sense::hover());
            kit::paint_icon(
                ui.painter(),
                SettingsIcon::Eye,
                rect.center(),
                16.0,
                colors.text,
            );
            ui.label(
                RichText::new(t!("export_listing.preview"))
                    .strong()
                    .color(colors.text),
            );
        })
        // The header is only rendered while the section is open.
        .body(|ui| {
            egui::Frame::new()
                .fill(colors.content)
                .stroke(egui::Stroke::new(1.0, colors.card_border))
                .corner_radius(CONTROL_RADIUS)
                .inner_margin(egui::Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    match options.format {
                        Format::Csv | Format::Text => {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(header_preview(options))
                                        .monospace()
                                        .color(colors.accent),
                                )
                                .wrap(),
                            );
                        }
                        Format::Tsv => {
                            let header = header_preview(options);
                            let cells_text = tsv_cells(&header);
                            cells(ui, cells_text.iter().map(String::as_str));
                        }
                        // The HTML header row is the column labels as table cells.
                        Format::Html => cells(
                            ui,
                            options
                                .columns
                                .iter()
                                .filter(|column| column.enabled)
                                .map(|column| column.label.as_str()),
                        ),
                    }
                });
            ui.add(
                egui::Label::new(
                    RichText::new(t!("export_listing.preview_note"))
                        .size(SECONDARY_SIZE)
                        .color(colors.secondary),
                )
                .wrap(),
            );
        });
}

/// Splits a TSV line on the tabs that separate cells, keeping tabs inside
/// quoted cells (the renderer quotes every header).
fn tsv_cells(line: &str) -> Vec<String> {
    let mut cells = vec![String::new()];
    let mut quoted = false;
    for character in line.chars() {
        match character {
            '"' => quoted = !quoted,
            '\t' if !quoted => {
                cells.push(String::new());
                continue;
            }
            _ => {}
        }
        cells
            .last_mut()
            .expect("starts with one cell")
            .push(character);
    }
    cells
}

/// Header cells laid out like a table row that wraps when narrow.
fn cells<'a>(ui: &mut egui::Ui, cells: impl Iterator<Item = &'a str>) {
    let colors = theme::settings_colors(ui.ctx());
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        for cell in cells {
            egui::Frame::new()
                .fill(colors.card)
                .stroke(egui::Stroke::new(1.0, colors.card_border))
                .corner_radius(4)
                .inner_margin(egui::Margin::symmetric(6, 2))
                .show(ui, |ui| {
                    ui.label(RichText::new(cell).strong().color(colors.text));
                });
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn tsv_cells_keep_quoted_tabs_together() {
        assert_eq!(
            super::tsv_cells("\"Name\"\t\"Left\tright\"\t\"Say \"\"hi\"\"\""),
            ["\"Name\"", "\"Left\tright\"", "\"Say \"\"hi\"\"\""]
        );
    }
}
