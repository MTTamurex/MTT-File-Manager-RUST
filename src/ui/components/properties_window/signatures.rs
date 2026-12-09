//! Digital Signatures tab: the signature list, and the selected signature's
//! details below it.
use super::widgets::{self, date_text, grid, row, separator};
use crate::app::properties::model::{Load, WindowModel};
use crate::infrastructure::windows::file_properties::signature::Trust;
use eframe::egui;
use rust_i18n::t;

const GOOD: egui::Color32 = egui::Color32::from_rgb(46, 160, 67);

pub fn show(ui: &mut egui::Ui, model: &WindowModel) {
    let Load::Ready(Some(info)) = &model.signature else {
        return widgets::loading(ui);
    };
    let subject = info
        .certificate
        .as_ref()
        .map_or("—", |certificate| certificate.subject.as_str());
    ui.label(t!("properties.signature_list"));
    ui.add_space(4.0);
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::Grid::new("properties_signature_list")
            .num_columns(3)
            .spacing([16.0, 6.0])
            .striped(true)
            .show(ui, |ui| {
                ui.label(egui::RichText::new(t!("properties.signer_column")).strong());
                ui.label(egui::RichText::new(t!("properties.digest_column")).strong());
                ui.label(egui::RichText::new(t!("properties.timestamp_column")).strong());
                ui.end_row();
                ui.label(subject);
                ui.label(info.hash_algorithm.as_deref().unwrap_or("—"));
                ui.label(
                    info.countersigned_at
                        .map(date_text)
                        .unwrap_or_else(|| t!("properties.not_available").to_string()),
                );
                ui.end_row();
            });
    });
    separator(ui);
    match &info.trust {
        Trust::Trusted => {
            ui.colored_label(GOOD, t!("properties.signature_valid"));
        }
        Trust::Untrusted(reason) => {
            widgets::error(ui, &t!("properties.signature_invalid"));
            widgets::secondary(ui, reason);
        }
    }
    ui.add_space(8.0);
    grid(ui, "properties_signature_details", |ui| {
        row(ui, &t!("properties.signer"), subject);
        row(
            ui,
            &t!("properties.issuer"),
            info.certificate
                .as_ref()
                .map_or("—", |certificate| certificate.issued_by.as_str()),
        );
    });
    ui.add_space(8.0);
    widgets::secondary(ui, &t!("properties.signature_hint"));
}
