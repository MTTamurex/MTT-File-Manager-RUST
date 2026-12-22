use crate::app::tab_preferences::{ArchiveOpenMode, NewTabLocation, TabPreferences};
use crate::ui::components::settings_ui::{self, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

pub fn render_location_row(ui: &mut egui::Ui, prefs: &mut TabPreferences) -> bool {
    let choices = [
        (NewTabLocation::Current, t!("settings.new_tab_current")),
        (NewTabLocation::Computer, t!("settings.startup_computer")),
        (NewTabLocation::Documents, t!("settings.startup_documents")),
        (
            NewTabLocation::UserProfile,
            t!("settings.startup_user_profile"),
        ),
        (NewTabLocation::Custom, t!("settings.startup_custom")),
    ];
    let custom = prefs.location == NewTabLocation::Custom;
    let (combo_changed, path_changed) = SettingRow::new(&t!("settings.new_tab_location"))
        .icon(SettingsIcon::Folder)
        .show_with_body(
            ui,
            |ui| {
                let mut changed = false;
                let selected = choices
                    .iter()
                    .find(|(value, _)| *value == prefs.location)
                    .unwrap();
                egui::ComboBox::from_id_salt("new_tab_location")
                    .popup_style(crate::ui::theme::stable_menu_rows.into())
                    .selected_text(selected.1.as_ref())
                    .show_ui(ui, |ui| {
                        for (value, label) in &choices {
                            changed |= ui
                                .selectable_value(&mut prefs.location, *value, label.as_ref())
                                .changed();
                        }
                    });
                changed
            },
            |ui| custom && super::startup_date_settings::custom_folder(ui, &mut prefs.custom_path),
        );
    combo_changed || path_changed
}

pub fn render_activate_row(ui: &mut egui::Ui, prefs: &mut TabPreferences) -> bool {
    let title = t!("settings.activate_new_tabs");
    let (changed, ()) = SettingRow::new(&title)
        .icon(SettingsIcon::Tabs)
        .description(&t!("settings.activate_new_tabs_description"))
        .show_with_body(
            ui,
            |ui| settings_ui::toggle_switch(ui, &mut prefs.activate_new_tabs, &title).changed(),
            |ui| settings_ui::hint(ui, &t!("settings.activate_new_tabs_ctrl_hint")),
        );
    changed
}

pub fn render_archives_row(ui: &mut egui::Ui, prefs: &mut TabPreferences) -> bool {
    let choices = [
        (
            ArchiveOpenMode::CurrentTab,
            t!("settings.archive_open_current_tab"),
        ),
        (ArchiveOpenMode::NewTab, t!("settings.archive_open_new_tab")),
        (
            ArchiveOpenMode::DefaultApp,
            t!("settings.archive_open_default_app"),
        ),
    ];
    SettingRow::new(&t!("settings.archive_open_mode"))
        .icon(SettingsIcon::Archive)
        .description(&t!("settings.archive_open_mode_description"))
        .show(ui, |ui| {
            let mut changed = false;
            let selected = choices
                .iter()
                .find(|(value, _)| *value == prefs.archive_open)
                .unwrap();
            egui::ComboBox::from_id_salt("archive_open_mode")
                .popup_style(crate::ui::theme::stable_menu_rows.into())
                .selected_text(selected.1.as_ref())
                .show_ui(ui, |ui| {
                    for (value, label) in &choices {
                        changed |= ui
                            .selectable_value(&mut prefs.archive_open, *value, label.as_ref())
                            .changed();
                    }
                });
            changed
        })
}

#[cfg(test)]
mod tests {
    #[test]
    fn ctrl_hint_has_its_own_translation_in_every_supported_language() {
        for locale in ["en", "pt-BR", "el", "ru", "zh-CN"] {
            let description =
                rust_i18n::t!("settings.activate_new_tabs_description", locale = locale);
            let hint = rust_i18n::t!("settings.activate_new_tabs_ctrl_hint", locale = locale);
            assert!(!description.contains("Ctrl"), "{locale}");
            assert!(hint.contains("Ctrl"), "{locale}");
            assert!(!hint.contains("activate_new_tabs_ctrl_hint"), "{locale}");
        }
    }
}
