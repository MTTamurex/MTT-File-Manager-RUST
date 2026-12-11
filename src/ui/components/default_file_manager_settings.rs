use crate::infrastructure::windows::default_file_manager::RegistrationStatus;
use crate::ui::components::settings_ui::{Badge, Card, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

#[derive(Default)]
pub struct DefaultFileManagerSettingsOutput {
    pub folder_action: Option<bool>,
    pub win_e_action: Option<bool>,
}

/// Rows that register MTT as the folder handler and as the Win+E target.
pub fn render_default_file_manager_rows(
    card: &mut Card,
    status: RegistrationStatus,
    pending: bool,
) -> DefaultFileManagerSettingsOutput {
    let pending_note = t!("settings.default_file_manager_pending");
    let mut enabled = status.is_active();
    let changed = card.row(|ui: &mut egui::Ui| {
        SettingRow::new(&t!("settings.default_file_manager_description"))
            .icon(SettingsIcon::Folder)
            .badge(Badge::Experimental)
            .warning(&t!("settings.default_file_manager_experimental_note"))
            .enabled(!pending, &pending_note)
            .toggle(ui, &mut enabled)
    });
    let mut win_e_enabled = status.win_e;
    let win_e_changed = card.row(|ui: &mut egui::Ui| {
        SettingRow::new(&t!("settings.win_e_open_mtt_description"))
            .icon(SettingsIcon::Keyboard)
            .badge(Badge::Experimental)
            .warning(&t!("settings.win_e_open_mtt_experimental_note"))
            .enabled(!pending, &pending_note)
            .toggle(ui, &mut win_e_enabled)
    });
    DefaultFileManagerSettingsOutput {
        folder_action: changed.then_some(enabled),
        win_e_action: win_e_changed.then_some(win_e_enabled),
    }
}
