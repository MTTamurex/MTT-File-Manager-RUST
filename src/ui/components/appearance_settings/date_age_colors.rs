use crate::ui::components::settings_ui::{SettingRow, SettingsIcon};
use crate::ui::date_age_colors::{self, Age};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render(ui: &mut egui::Ui, app: &mut crate::app::ImageViewerApp) {
    let preferences = &mut app.date_age_colors;
    let previous = *preferences;
    let mut enabled = preferences.enabled;
    SettingRow::new(&t!("settings.date_age_colors"))
        .icon(SettingsIcon::Calendar)
        .toggle_with_body(ui, &mut enabled, |ui, enabled| {
            ui.add_enabled_ui(enabled, |ui| {
                for (age, label) in [
                    (Age::Hour, t!("settings.date_age_last_hour_color")),
                    (Age::Day, t!("settings.date_age_last_day_color")),
                    (Age::Week, t!("settings.date_age_last_week_color")),
                ] {
                    let color = preferences.color(age, ui.visuals().dark_mode);
                    let mut rgb = [color.r(), color.g(), color.b()];
                    ui.horizontal(|ui| {
                        if super::color_row::label_and_color_button(ui, &label, &mut rgb) {
                            *preferences.custom_color_mut(age) = Some(rgb);
                        }
                    });
                }
            });
        });
    preferences.enabled = enabled;
    if previous != *preferences {
        date_age_colors::remember(ui.ctx(), *preferences);
        app.save_preferences();
        app.save_preferences_async();
    }
}
