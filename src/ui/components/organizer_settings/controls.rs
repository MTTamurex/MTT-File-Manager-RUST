use crate::app::ImageViewerApp;
use crate::ui::components::settings_ui::{Group, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render_global_toggle(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    let state = &mut app.organizer_state;
    let pending = state.global_pause.is_pending();
    let mut enabled = !state.global_pause.paused;
    let toggled = Group::new(&t!("organizer.group_automation")).show(ui, |card| {
        card.row(|ui| {
            let title = t!("organizer.enable_disable_all");
            let (toggled, ()) = SettingRow::new(&title)
                .icon(SettingsIcon::Folders)
                .description(&t!("organizer.global_toggle_hint"))
                .show_with_body(
                    ui,
                    |ui| {
                        ui.add_enabled_ui(!pending, |ui| {
                            crate::ui::components::settings_ui::toggle_switch(
                                ui,
                                &mut enabled,
                                &title,
                            )
                        })
                        .inner
                        .clicked()
                    },
                    |ui| {
                        if pending {
                            ui.spinner();
                        }
                    },
                );
            toggled
        })
    });
    if toggled {
        if let Err(error) = state.global_pause.toggle(&state.manager) {
            app.notifications.warning(error.to_string());
        }
    }
}
