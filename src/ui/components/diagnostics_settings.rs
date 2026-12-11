//! Diagnostics page: anonymous diagnostic log switch, its folder and privacy notes.

use crate::ui::components::settings_ui::{self, Group, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

pub struct DiagnosticsOutput {
    pub mode_changed: bool,
    pub open_folder: bool,
}

pub fn render(ui: &mut egui::Ui, diagnostic_mode: &mut bool) -> DiagnosticsOutput {
    settings_ui::section_header(
        ui,
        &t!("settings.diagnostics"),
        &t!("settings.diagnostics_description"),
    );
    Group::new(&t!("settings.group_diagnostic_log")).show(ui, |card| {
        let mode_changed = card.row(|ui| {
            SettingRow::new(&t!("settings.diagnostics_enable"))
                .icon(SettingsIcon::Activity)
                .description(&t!("settings.diagnostics_note"))
                .toggle(ui, diagnostic_mode)
        });
        let open_folder = card.row(|ui| {
            SettingRow::new(&t!("settings.diagnostics_log_folder"))
                .icon(SettingsIcon::Folder)
                .show(ui, |ui| {
                    ui.button(t!("settings.diagnostics_open_folder")).clicked()
                })
        });
        card.row(|ui| {
            SettingRow::new(&t!("settings.diagnostics_privacy_title"))
                .icon(SettingsIcon::ShieldCheck)
                .description(&t!("settings.diagnostics_privacy_scope"))
                .stacked(ui, |ui| {
                    settings_ui::hint(ui, &t!("settings.diagnostics_privacy_excludes"));
                    settings_ui::hint(ui, &t!("settings.diagnostics_privacy_transmission"));
                })
        });
        DiagnosticsOutput {
            mode_changed,
            open_folder,
        }
    })
}
