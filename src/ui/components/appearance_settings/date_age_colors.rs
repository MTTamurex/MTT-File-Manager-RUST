use crate::ui::components::settings_ui;
use crate::ui::date_age_colors::{self, Age};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render(ui: &mut egui::Ui, app: &mut crate::app::ImageViewerApp) {
    let preferences = &mut app.date_age_colors;
    let previous = *preferences;
    settings_ui::toggle_row(
        ui,
        &t!("settings.date_age_colors"),
        &mut preferences.enabled,
    );
    ui.add_enabled_ui(preferences.enabled, |ui| {
        for (age, label) in [
            (Age::Hour, t!("settings.date_age_last_hour_color")),
            (Age::Day, t!("settings.date_age_last_day_color")),
            (Age::Week, t!("settings.date_age_last_week_color")),
        ] {
            let color = preferences.color(age, ui.visuals().dark_mode);
            let mut rgb = [color.r(), color.g(), color.b()];
            ui.horizontal(|ui| {
                ui.label(label.as_ref());
                if ui.color_edit_button_srgb(&mut rgb).changed() {
                    *preferences.custom_color_mut(age) = Some(rgb);
                }
            });
        }
    });
    if previous != *preferences {
        date_age_colors::remember(ui.ctx(), *preferences);
        app.save_preferences();
        app.save_preferences_async();
    }
}
