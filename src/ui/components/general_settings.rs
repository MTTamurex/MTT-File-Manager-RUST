use crate::app::navigation_state::QuickAccessPlacement;
use crate::app::ImageViewerApp;
use crate::ui::components::settings_ui::{self, Group, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

pub struct GeneralSettingsOutput {
    pub language_changed: bool,
    pub startup_date_changed: bool,
    pub quick_access_changed: bool,
    pub recycle_bin_changed: bool,
    pub minimize_to_tray_changed: bool,
    pub default_file_manager_action: Option<bool>,
    pub win_e_action: Option<bool>,
}

pub fn render_general_settings_section(
    ui: &mut egui::Ui,
    app: &mut ImageViewerApp,
) -> GeneralSettingsOutput {
    settings_ui::section_header(
        ui,
        &t!("settings.general"),
        &t!("settings.general_description"),
    );

    let (language_changed, date_changed) =
        Group::new(&t!("settings.group_language_region")).show(ui, |card| {
            (
                card.row(super::language_settings::render_language_row),
                card.row(|ui| super::startup_date_settings::render_date_format_row(ui, app)),
            )
        });

    let startup_tabs_changed = Group::new(&t!("settings.group_startup_tabs")).show(ui, |card| {
        let startup = card.row(|ui| super::startup_date_settings::render_startup_row(ui, app));
        let prefs = &mut app.tab_preferences;
        let location = card.row(|ui| super::tab_settings::render_location_row(ui, prefs));
        let activate = card.row(|ui| super::tab_settings::render_activate_row(ui, prefs));
        let archives = card.row(|ui| super::tab_settings::render_archives_row(ui, prefs));
        startup || location || activate || archives
    });

    let mut quick_access_changed = false;
    let mut recycle_bin_changed = false;
    let mut minimize_to_tray_changed = false;
    Group::new(&t!("settings.group_window")).show(ui, |card| {
        quick_access_changed = card.row(|ui| render_quick_access_row(ui, app));
        recycle_bin_changed = card.row(|ui| {
            SettingRow::new(&t!("settings.show_recycle_bin"))
                .icon(SettingsIcon::RecycleBin)
                .toggle(ui, &mut app.show_recycle_bin)
        });
        minimize_to_tray_changed = card.row(|ui| {
            SettingRow::new(&t!("settings.minimize_to_tray"))
                .icon(SettingsIcon::Minimize)
                .toggle(ui, &mut app.minimize_to_tray)
        });
        card.row(|ui| {
            let changed = SettingRow::new(&t!("settings.always_on_top"))
                .icon(SettingsIcon::Pin)
                .toggle(ui, &mut app.always_on_top);
            if changed {
                crate::ui::always_on_top::apply(ui.ctx(), app.always_on_top);
                app.save_preferences();
                app.save_preferences_async();
            }
        });
        card.row(|ui| super::instance_settings::render(ui, app));
    });

    let default_file_manager =
        Group::new(&t!("settings.group_default_file_manager")).show(ui, |card| {
            super::default_file_manager_settings::render_default_file_manager_rows(
                card,
                app.default_file_manager_settings.status,
                app.default_file_manager_settings.result_receiver.is_some(),
            )
        });

    GeneralSettingsOutput {
        language_changed,
        startup_date_changed: date_changed || startup_tabs_changed,
        quick_access_changed,
        recycle_bin_changed,
        minimize_to_tray_changed,
        default_file_manager_action: default_file_manager.folder_action,
        win_e_action: default_file_manager.win_e_action,
    }
}

/// Quick Access switch, with its position chosen underneath.
fn render_quick_access_row(ui: &mut egui::Ui, app: &mut ImageViewerApp) -> bool {
    let title = t!("settings.show_quick_access_sidebar");
    let placements: [(QuickAccessPlacement, &str); 2] = [
        (
            QuickAccessPlacement::Sidebar,
            &t!("settings.quick_access_position_sidebar"),
        ),
        (
            QuickAccessPlacement::Horizontal,
            &t!("settings.quick_access_position_horizontal"),
        ),
    ];
    let (toggled, placed) = SettingRow::new(&title)
        .icon(SettingsIcon::Sidebar)
        .show_with_body(
            ui,
            |ui| settings_ui::toggle_switch(ui, &mut app.show_quick_access, &title).changed(),
            |ui| {
                settings_ui::hint(ui, &t!("settings.quick_access_position"));
                let selected = placements
                    .iter()
                    .position(|(placement, _)| *placement == app.quick_access_placement)
                    .unwrap_or(0);
                let labels: Vec<&str> = placements.iter().map(|(_, label)| *label).collect();
                let index = settings_ui::segmented_choice(ui, &labels, selected)?;
                app.quick_access_placement = placements[index].0;
                Some(())
            },
        );
    toggled || placed.is_some()
}
