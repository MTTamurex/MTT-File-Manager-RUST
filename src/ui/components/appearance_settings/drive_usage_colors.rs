use crate::ui::components::settings_ui;
use crate::ui::drive_usage_colors::{self, DriveUsageColors};
use eframe::egui;
use rust_i18n::t;

const LABEL_WIDTH: f32 = 150.0;

pub(super) fn render(ui: &mut egui::Ui, app: &mut crate::app::ImageViewerApp) {
    settings_ui::subsection_header(ui, &t!("settings.drive_usage_colors"), "");
    let colors = &mut app.drive_usage_colors;
    let previous = *colors;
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
            let label = ui.label(label.as_ref());
            ui.add_space((LABEL_WIDTH - label.rect.width()).max(0.0));
            if ui.color_edit_button_srgb(&mut rgb).changed() {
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
    if previous != *colors {
        drive_usage_colors::remember(ui.ctx(), *colors);
        app.save_preferences();
        app.save_preferences_async();
    }
}
