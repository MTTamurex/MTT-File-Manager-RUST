use crate::app::ImageViewerApp;
use crate::ui::components::settings_ui::{self, Group, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

pub(super) fn field_label(ui: &mut egui::Ui, key: &str) {
    let text = t!(key);
    let label = ui.label(
        egui::RichText::new(text.as_ref()).color(crate::ui::theme::secondary_text_color(ui.ctx())),
    );
    settings_ui::reveal::mark(ui, &text, label.rect.expand(4.0));
}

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
                            settings_ui::toggle_switch(ui, &mut enabled, &title)
                        })
                        .inner
                        .changed()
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
