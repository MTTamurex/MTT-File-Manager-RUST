use crate::ui::components::settings_ui::{SettingRow, SettingsIcon};
use crate::ui::drive_usage_colors::{self, DriveUsageColors};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render(ui: &mut egui::Ui, app: &mut crate::app::ImageViewerApp) {
    let colors = &mut app.drive_usage_colors;
    let previous = *colors;
    SettingRow::new(&t!("settings.drive_usage_colors"))
        .icon(SettingsIcon::Drive)
        .stacked(ui, |ui| render_colors(ui, colors));
    if previous != *colors {
        drive_usage_colors::remember(ui.ctx(), *colors);
        app.save_preferences();
        app.save_preferences_async();
    }
}

fn render_colors(ui: &mut egui::Ui, colors: &mut DriveUsageColors) {
    let (normal, critical) = (colors.normal(), colors.critical());
    for (label, current, custom) in [
        (
            t!("settings.drive_usage_normal_color"),
            normal,
            &mut colors.normal,
        ),
        (
            t!("settings.drive_usage_critical_color"),
            critical,
            &mut colors.critical,
        ),
    ] {
        let mut rgb = [current.r(), current.g(), current.b()];
        ui.horizontal(|ui| {
            if super::color_row::label_and_color_button(ui, &label, &mut rgb) {
                *custom = Some(rgb);
            }
        });
    }
    if colors.is_customized() {
        ui.add_space(8.0);
        if ui
            .button(t!("settings.file_type_restore_default").as_ref())
            .clicked()
        {
            *colors = DriveUsageColors::default();
        }
    }
}
