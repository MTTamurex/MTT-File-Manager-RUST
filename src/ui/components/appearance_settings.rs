use crate::app::navigation_state::ThemeMode;
use crate::ui::components::settings_ui::{self, Group, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

mod clipboard_highlights;
mod color_row;
mod date_age_colors;
mod drive_usage_colors;
mod file_type_colors;
mod icon_pack_settings;
mod media_preview_settings;
mod window_effects;

pub fn render_appearance_page(ui: &mut egui::Ui, app: &mut crate::app::ImageViewerApp) -> bool {
    settings_ui::section_header(
        ui,
        &t!("settings.appearance"),
        &t!("settings.appearance_description"),
    );
    let changed = Group::new(&t!("settings.group_theme_text")).show(ui, |card| {
        let changed = card.row(|ui| render_theme_settings(ui, &mut app.theme_mode));
        window_effects::render(card, app);
        card.row(|ui| super::font_settings::render(ui, &app.app_state_db));
        changed
    });

    Group::new(&t!("settings.file_lists")).show(ui, |card| {
        card.row(|ui| {
            let changed = SettingRow::new(&t!("settings.alternating_row_colors"))
                .icon(SettingsIcon::List)
                .toggle(ui, &mut app.list_stripes_enabled);
            if changed {
                crate::ui::list_stripes::remember(ui.ctx(), app.list_stripes_enabled);
                app.save_preferences();
                app.save_preferences_async();
            }
        });
        media_preview_settings::render(card, app);
    });

    Group::new(&t!("settings.group_colors")).show(ui, |card| {
        card.row(|ui| clipboard_highlights::render(ui, app));
        card.row(|ui| date_age_colors::render(ui, app));
        card.row(|ui| file_type_colors::render(ui, app));
        card.row(|ui| {
            let previous = app.folder_appearance;
            render_folder_appearance(ui, &mut app.folder_appearance);
            if previous != app.folder_appearance {
                app.apply_folder_appearance(ui.ctx());
                app.save_preferences();
                app.save_preferences_async();
            }
        });
        card.row(|ui| drive_usage_colors::render(ui, app));
    });

    Group::new(&t!("settings.group_icons")).show(ui, |card| {
        card.row(|ui| icon_pack_settings::render(ui, app));
    });
    changed
}

fn render_theme_settings(ui: &mut egui::Ui, theme_mode: &mut ThemeMode) -> bool {
    let modes: [(ThemeMode, &str); 7] = [
        (ThemeMode::Light, &t!("settings.theme_light")),
        (ThemeMode::Dark, &t!("settings.theme_dark")),
        (ThemeMode::DarkDeep, &t!("settings.theme_dark_deep")),
        (ThemeMode::GitHubDark, &t!("settings.theme_github_dark")),
        (ThemeMode::SoftGraphite, &t!("settings.theme_soft_graphite")),
        (ThemeMode::WarmIvory, &t!("settings.theme_warm_ivory")),
        (ThemeMode::System, &t!("settings.theme_system")),
    ];
    SettingRow::new(&t!("settings.themes"))
        .icon(SettingsIcon::Palette)
        .description(&t!("settings.theme_apply_immediately"))
        .stacked(ui, |ui| {
            let selected = modes
                .iter()
                .position(|(mode, _)| mode == theme_mode)
                .unwrap_or(0);
            let labels: Vec<&str> = modes.iter().map(|(_, name)| *name).collect();
            let index = settings_ui::choice_list(ui, &labels, selected);
            if let Some(index) = index {
                *theme_mode = modes[index].0;
            }
            index.is_some()
        })
}

fn render_folder_appearance(
    ui: &mut egui::Ui,
    appearance: &mut crate::domain::folder_appearance::FolderAppearance,
) {
    use crate::domain::folder_appearance::FolderAppearance;
    let labels = [
        t!("settings.folder_original"),
        t!("settings.folder_pastel_yellow"),
        t!("settings.folder_blue_gray"),
        t!("settings.folder_dark_slate_blue"),
        t!("settings.folder_lavender"),
    ];
    let labels: Vec<&str> = labels.iter().map(|label| label.as_ref()).collect();
    SettingRow::new(&t!("settings.folder_colors"))
        .icon(SettingsIcon::FolderFilled)
        .stacked(ui, |ui| {
            let selected = FolderAppearance::ALL
                .iter()
                .position(|value| value == appearance)
                .unwrap_or(0);
            if let Some(index) = settings_ui::choice_list(ui, &labels, selected) {
                *appearance = FolderAppearance::ALL[index];
            }
        });
}
