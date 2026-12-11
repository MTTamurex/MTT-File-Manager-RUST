use crate::app::ImageViewerApp;
use crate::infrastructure::windows::app_instances::{
    allows_multiple_instances, ALLOW_MULTIPLE_INSTANCES_KEY,
};
use crate::ui::components::settings_ui::{SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    // Read the shared preference rather than caching it per instance. It is
    // written independently of session snapshots so older instances cannot
    // overwrite the policy when saving their own preferences.
    let value = app
        .app_state_db
        .get_preference(ALLOW_MULTIPLE_INSTANCES_KEY);
    let mut allow_multiple = allows_multiple_instances(value.as_deref());
    let title = t!("settings.allow_multiple_instances");
    let note = t!("settings.existing_instances_remain_open");
    let mut row = SettingRow::new(&title).icon(SettingsIcon::Layers);
    if !allow_multiple {
        row = row.description(&note);
    }
    if row.toggle(ui, &mut allow_multiple) {
        match app.app_state_db.set_preference(
            ALLOW_MULTIPLE_INSTANCES_KEY,
            if allow_multiple { "true" } else { "false" },
        ) {
            Ok(()) if !allow_multiple => {
                app.notifications
                    .info(t!("settings.existing_instances_remain_open").to_string());
            }
            Ok(()) => {}
            Err(error) => {
                log::warn!("[INSTANCES] Could not save the instance preference: {error}");
                app.notifications
                    .error(t!("settings.instance_preference_save_failed").to_string());
            }
        }
    }
}
