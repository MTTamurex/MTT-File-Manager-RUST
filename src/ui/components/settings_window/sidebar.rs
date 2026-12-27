use crate::app::navigation_state::SettingsSection;
use crate::ui::components::settings_ui::{self, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

/// Sidebar entries in display order, as (translation key, icon, section).
pub(super) const ENTRIES: [(&str, SettingsIcon, SettingsSection); 12] = [
    (
        "settings.general",
        SettingsIcon::Sliders,
        SettingsSection::General,
    ),
    (
        "settings.file_browsing",
        SettingsIcon::Folder,
        SettingsSection::FileBrowsing,
    ),
    (
        "settings.file_operations",
        SettingsIcon::Transfer,
        SettingsSection::FileOperations,
    ),
    (
        "settings.appearance",
        SettingsIcon::Palette,
        SettingsSection::Appearance,
    ),
    (
        "settings.diagnostics",
        SettingsIcon::Activity,
        SettingsSection::Diagnostics,
    ),
    (
        "settings.graphics",
        SettingsIcon::Display,
        SettingsSection::Graphics,
    ),
    (
        "settings.shortcuts",
        SettingsIcon::Keyboard,
        SettingsSection::Shortcuts,
    ),
    ("settings.tags", SettingsIcon::Tag, SettingsSection::Tags),
    (
        "settings.organizer",
        SettingsIcon::Folders,
        SettingsSection::Organizer,
    ),
    (
        "settings.indexing",
        SettingsIcon::Database,
        SettingsSection::Indexing,
    ),
    (
        "settings.virtual_drives",
        SettingsIcon::Drive,
        SettingsSection::VirtualDrives,
    ),
    ("settings.about", SettingsIcon::Info, SettingsSection::About),
];

pub(super) fn render_settings_sidebar(
    ui: &mut egui::Ui,
    active_section: &mut SettingsSection,
) -> bool {
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.add_space(8.0);

    let mut clicked = false;
    for (key, icon, section) in ENTRIES {
        if settings_ui::nav_item(ui, icon, &t!(key), *active_section == section) {
            *active_section = section;
            clicked = true;
        }
    }
    if let Some(rect) = super::body_scroll::clipped_focus_target(ui, ui.clip_rect().size()) {
        ui.scroll_to_rect(rect, None);
    }
    clicked
}
