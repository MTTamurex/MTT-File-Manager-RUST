use crate::app::navigation_state::SettingsSection;
use crate::ui::components::settings_ui;
use eframe::egui;
use rust_i18n::t;

/// Sidebar entries in display order, as (translation key, section).
const ENTRIES: [(&str, SettingsSection); 12] = [
    ("settings.general", SettingsSection::General),
    ("settings.file_browsing", SettingsSection::FileBrowsing),
    ("settings.file_operations", SettingsSection::FileOperations),
    ("settings.appearance", SettingsSection::Appearance),
    ("settings.diagnostics", SettingsSection::Diagnostics),
    ("settings.graphics", SettingsSection::Graphics),
    ("settings.shortcuts", SettingsSection::Shortcuts),
    ("settings.tags", SettingsSection::Tags),
    ("settings.organizer", SettingsSection::Organizer),
    ("settings.indexing", SettingsSection::Indexing),
    ("settings.virtual_drives", SettingsSection::VirtualDrives),
    ("settings.about", SettingsSection::About),
];

pub(super) fn render_settings_sidebar(ui: &mut egui::Ui, active_section: &mut SettingsSection) {
    ui.spacing_mut().item_spacing.y = 4.0;
    ui.add_space(8.0);

    for (key, section) in ENTRIES {
        if settings_ui::nav_item(ui, &t!(key), *active_section == section) {
            *active_section = section;
        }
    }
}
