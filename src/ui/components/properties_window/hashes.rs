//! Hashes tab (MTT's own): a checksum of the file, computed on demand.
use super::widgets::{self, grid, separator};
use super::window::Intent;
use crate::app::properties::model::WindowModel;
use crate::infrastructure::windows::file_properties::hashes::Algorithm;
use crate::infrastructure::windows::formatting::format_size;
use eframe::egui;
use rust_i18n::t;

const COPY_WIDTH: f32 = 28.0;

pub fn show(ui: &mut egui::Ui, model: &mut WindowModel, intents: &mut Vec<Intent>) {
    let hashes = &mut model.hashes;
    grid(ui, "properties_hash_algorithm", |ui| {
        ui.label(t!("properties.algorithm"));
        // The row takes the button's height so the selector and the button
        // share one vertical center.
        let row_size = egui::vec2(ui.available_width(), widgets::BUTTON_SIZE.y);
        let row_layout = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(row_size, row_layout, |ui| {
            egui::ComboBox::from_id_salt("properties_algorithm")
                .popup_style(crate::ui::theme::stable_menu_rows.into())
                .selected_text(hashes.algorithm.label())
                .show_ui(ui, |ui| {
                    for algorithm in Algorithm::ALL {
                        ui.selectable_value(&mut hashes.algorithm, algorithm, algorithm.label());
                    }
                });
            let computed = hashes.values.contains_key(&hashes.algorithm);
            if widgets::button(
                ui,
                &t!("properties.calculate"),
                hashes.job.is_none() && !computed,
            ) {
                intents.push(Intent::StartHash(hashes.algorithm));
            }
        });
        ui.end_row();
    });
    if let Some(job) = hashes.job {
        ui.add_space(8.0);
        let fraction = if job.total == 0 {
            0.0
        } else {
            job.done as f32 / job.total as f32
        };
        ui.horizontal(|ui| {
            ui.add(
                egui::ProgressBar::new(fraction)
                    .desired_width(ui.available_width() - widgets::BUTTON_SIZE.x - 8.0)
                    .text(format!(
                        "{}  {} / {}",
                        job.algorithm.label(),
                        format_size(job.done),
                        format_size(job.total)
                    )),
            );
            if widgets::button(ui, &t!("properties.cancel"), true) {
                intents.push(Intent::CancelHash);
            }
        });
    }
    if let Some(error) = &hashes.error {
        widgets::error(ui, error);
    }
    if hashes.values.is_empty() {
        return;
    }
    separator(ui);
    for (algorithm, value) in &hashes.values {
        ui.label(format!("{}:", algorithm.label()));
        ui.horizontal_top(|ui| {
            // The copy button keeps its place inside the page; the value wraps.
            let width = (ui.available_width() - COPY_WIDTH - ui.spacing().item_spacing.x).max(0.0);
            ui.allocate_ui(egui::vec2(width, 0.0), |ui| {
                ui.add(
                    egui::Label::new(egui::RichText::new(value).monospace())
                        .wrap()
                        .selectable(true),
                );
            });
            if ui
                .add_sized([COPY_WIDTH, 22.0], egui::Button::new("⧉"))
                .on_hover_text(t!("properties.copy"))
                .clicked()
            {
                ui.ctx().copy_text(value.clone());
            }
        });
        ui.add_space(8.0);
    }
}
