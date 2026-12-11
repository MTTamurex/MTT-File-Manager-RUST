use crate::ui::components::settings_ui::{self, Badge, Group, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

const APP_NAME: &str = "MTT File Manager";
const REPOSITORY_URL: &str = "https://github.com/MTTamurex/MTT-File-Manager-RUST";

pub fn render_about_settings_section(ui: &mut egui::Ui, app: &mut crate::app::ImageViewerApp) {
    #[cfg(not(feature = "online-updates"))]
    let _ = app;
    settings_ui::section_header(ui, &t!("settings.about"), &t!("settings.about_description"));
    Group::new(&t!("settings.group_application")).show(ui, |card| {
        card.row(|ui| {
            SettingRow::new(APP_NAME)
                .icon(SettingsIcon::Info)
                .badge(Badge::Beta)
                .description(&t!("settings.about_notice"))
                .stacked(ui, |_| ())
        });
        card.row(|ui| {
            SettingRow::new(&t!("settings.about_version"))
                .icon(SettingsIcon::Tag)
                .show(ui, |ui| ui.label(env!("CARGO_PKG_VERSION")))
        });
        card.row(|ui| {
            SettingRow::new(&t!("settings.about_repository"))
                .icon(SettingsIcon::Folders)
                .description(REPOSITORY_URL)
                .show(ui, |ui| {
                    let label = t!("settings.about_open_repository");
                    if settings_ui::icon_button(ui, SettingsIcon::ExternalLink, &label).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(REPOSITORY_URL));
                    }
                })
        });
        card.row(|ui| {
            SettingRow::new(&t!("settings.about_license"))
                .icon(SettingsIcon::ShieldCheck)
                .description(&t!("settings.about_license_value"))
                .stacked(ui, |_| ())
        });
        card.row(|ui| {
            SettingRow::new(&t!("settings.about_third_party"))
                .icon(SettingsIcon::Layers)
                .description(&t!("settings.about_third_party_value"))
                .stacked(ui, |_| ())
        });
    });
    #[cfg(feature = "online-updates")]
    crate::ui::components::update_settings::settings(ui, app);
}
