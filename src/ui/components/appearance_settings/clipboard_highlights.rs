use crate::application::ClipboardOp;
use crate::ui::clipboard_feedback;
use crate::ui::components::settings_ui::{SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render(ui: &mut egui::Ui, app: &mut crate::app::ImageViewerApp) {
    let preferences = &mut app.clipboard_highlights;
    let previous = *preferences;
    let mut enabled = preferences.enabled;
    SettingRow::new(&t!("settings.highlight_copied_cut_items"))
        .icon(SettingsIcon::Copy)
        .toggle_with_body(ui, &mut enabled, |ui, enabled| {
            ui.add_enabled_ui(enabled, |ui| {
                for (operation, label) in [
                    (ClipboardOp::Copy, t!("settings.copied_items_color")),
                    (ClipboardOp::Move, t!("settings.cut_items_color")),
                ] {
                    let color = preferences.color(operation, ui.visuals().dark_mode);
                    let mut rgb = [color.r(), color.g(), color.b()];
                    ui.horizontal(|ui| {
                        if super::color_row::label_and_color_button(ui, &label, &mut rgb) {
                            match operation {
                                ClipboardOp::Copy => preferences.copy_color = Some(rgb),
                                ClipboardOp::Move => preferences.cut_color = Some(rgb),
                            }
                        }
                    });
                }
            });
        });
    preferences.enabled = enabled;
    if previous != *preferences {
        clipboard_feedback::remember(ui.ctx(), *preferences);
        app.save_preferences();
        app.save_preferences_async();
    }
}
