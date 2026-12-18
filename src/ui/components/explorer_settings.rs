use crate::app::explorer_preferences::ListColumnSizeMode;
use crate::app::sidebar_mode::SidebarMode;
use crate::app::ImageViewerApp;
use crate::ui::components::settings_ui::{self, Group, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

/// One of the three mutually exclusive column sizing mode rows. Clicking an active
/// switch is rejected: exactly one mode stays selected at all times.
fn mode_row(
    ui: &mut egui::Ui,
    row: SettingRow<'_>,
    label: &str,
    mode: &mut ListColumnSizeMode,
    target: ListColumnSizeMode,
) -> bool {
    let active = *mode == target;
    let mut value = active;
    let clicked = row.show(ui, |ui| {
        settings_ui::toggle_switch(ui, &mut value, label).changed()
    });
    if !clicked {
        return false;
    }
    if active {
        ui.ctx().request_repaint();
        return false;
    }
    *mode = target;
    true
}

/// Normal, Compact or Auto-hide, the same modes the sidebar button cycles.
fn sidebar_mode_row(ui: &mut egui::Ui, mode: &mut SidebarMode) -> bool {
    let modes = SidebarMode::ALL;
    let labels: Vec<_> = modes.iter().map(|mode| mode.label()).collect();
    let labels: Vec<&str> = labels.iter().map(|label| label.as_ref()).collect();
    SettingRow::new(&t!("settings.sidebar_mode"))
        .icon(SettingsIcon::Sidebar)
        .description(&t!("settings.sidebar_mode_description"))
        .stacked(ui, |ui| {
            let selected = modes.iter().position(|value| value == mode).unwrap_or(0);
            let index = settings_ui::choice_list(ui, &labels, selected);
            if let Some(index) = index {
                *mode = modes[index];
            }
            index.is_some()
        })
}

pub(crate) fn render(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    settings_ui::section_header(
        ui,
        &t!("settings.file_browsing"),
        &t!("settings.file_browsing_description"),
    );
    let mut mode = app.explorer_preferences.column_size_mode;
    let modes = [
        (
            "settings.auto_resize_columns",
            "settings.auto_resize_columns_description",
            SettingsIcon::Columns,
            ListColumnSizeMode::AutoFit,
        ),
        (
            "settings.fit_columns_to_panel",
            "settings.fit_columns_to_panel_description",
            SettingsIcon::Table,
            ListColumnSizeMode::FitToPanel,
        ),
        (
            "settings.remember_column_widths",
            "settings.remember_column_widths_description",
            SettingsIcon::Folder,
            ListColumnSizeMode::RememberPerFolder,
        ),
    ];
    let mode_changed = Group::new(&t!("settings.group_column_sizing")).show(ui, |card| {
        let mut changed = false;
        for (title, description, icon, target) in modes {
            let (title, description) = (t!(title), t!(description));
            changed |= card.row(|ui| {
                let row = SettingRow::new(&title).icon(icon).description(&description);
                mode_row(ui, row, &title, &mut mode, target)
            });
        }
        changed
    });

    let prefs = &mut app.explorer_preferences;
    let (preview_changed, sidebar_changed) =
        Group::new(&t!("settings.group_lists_sidebar")).show(ui, |card| {
            let preview = card.row(|ui| {
                SettingRow::new(&t!("settings.hover_preview"))
                    .icon(SettingsIcon::Eye)
                    .description(&t!("settings.hover_preview_description"))
                    .toggle(ui, &mut prefs.hover_preview)
            });
            let sidebar = card.row(|ui| {
                SettingRow::new(&t!("settings.sidebar_unified_scroll"))
                    .icon(SettingsIcon::List)
                    .description(&t!("settings.sidebar_unified_scroll_description"))
                    .toggle(ui, &mut prefs.sidebar_unified_scroll)
            });
            let sidebar_mode = card.row(|ui| sidebar_mode_row(ui, &mut prefs.sidebar_mode));
            (preview, sidebar || sidebar_mode)
        });

    let autohide_changed = Group::new(&t!("settings.group_autohide"))
        .description(&t!("settings.autohide_description"))
        .show(ui, |card| {
            card.row(|ui| {
                SettingRow::new(&t!("settings.autohide_preview_panel"))
                    .icon(SettingsIcon::Info)
                    .toggle(ui, &mut prefs.autohide_preview_panel)
            })
        });

    let copy_path_changed = Group::new(&t!("settings.group_copy_path"))
        .description(&t!("settings.copy_path_description"))
        .show(ui, |card| {
            let quotes = card.row(|ui| {
                SettingRow::new(&t!("settings.copy_path_quotes"))
                    .icon(SettingsIcon::Copy)
                    .toggle(ui, &mut prefs.copy_path_quotes)
            });
            let slashes = card.row(|ui| {
                SettingRow::new(&t!("settings.copy_path_forward_slashes"))
                    .icon(SettingsIcon::Terminal)
                    .toggle(ui, &mut prefs.copy_path_forward_slashes)
            });
            quotes || slashes
        });

    if sidebar_changed {
        ui.ctx().request_repaint();
    }
    if mode_changed && !matches!(mode, ListColumnSizeMode::RememberPerFolder) {
        app.pending_list_column_autofit = true;
        if let Some(panel) = app.dual_panel_inactive_state.as_mut() {
            panel.pending_list_column_autofit = true;
        }
    }
    if mode_changed || preview_changed || sidebar_changed || autohide_changed || copy_path_changed {
        app.explorer_preferences.column_size_mode = mode;
        app.save_preferences();
        app.save_preferences_async();
    }
}
