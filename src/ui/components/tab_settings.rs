use crate::app::tab_preferences::{ArchiveOpenMode, NewTabLocation, TabLayout, TabPreferences};
use crate::ui::components::settings_ui::{self, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

pub(super) fn render_layout_rows(card: &mut settings_ui::Card<'_>, layout: &mut TabLayout) -> bool {
    let previous = *layout;
    let mut choice = |title: &str, description: &str, labels: [&str; 2], selected: &mut bool| {
        card.row(|ui| {
            SettingRow::new(title)
                .icon(SettingsIcon::Tabs)
                .description(description)
                .stacked(ui, |ui| {
                    if let Some(index) =
                        settings_ui::adaptive_choice(ui, &labels, usize::from(*selected))
                    {
                        *selected = index == 1;
                        ui.ctx().request_repaint();
                    }
                });
        });
    };
    choice(
        &t!("settings.tab_orientation"),
        &t!("settings.tab_orientation_description"),
        [
            &t!("settings.tabs_horizontal"),
            &t!("settings.tabs_vertical"),
        ],
        &mut layout.vertical,
    );
    if layout.vertical {
        choice(
            &t!("settings.vertical_tabs_placement"),
            &t!("settings.vertical_tabs_placement_description"),
            [&t!("settings.tabs_right"), &t!("settings.tabs_left")],
            &mut layout.left_of_sidebar,
        );
        choice(
            &t!("settings.vertical_tabs_mode"),
            &t!("settings.vertical_tabs_mode_description"),
            [&t!("settings.tabs_expanded"), &t!("settings.tabs_compact")],
            &mut layout.compact,
        );
        if layout.compact {
            card.row(|ui| {
                SettingRow::new(&t!("settings.tabs_expand_on_hover"))
                    .icon(SettingsIcon::Tabs)
                    .description(&t!("settings.tabs_expand_on_hover_description"))
                    .toggle(ui, &mut layout.expand_on_hover);
            });
        }
    }
    *layout != previous
}

pub fn render_location_row(ui: &mut egui::Ui, prefs: &mut TabPreferences) -> bool {
    let choices = [
        (NewTabLocation::Current, t!("settings.new_tab_current")),
        (NewTabLocation::Computer, t!("settings.startup_computer")),
        (NewTabLocation::Documents, t!("settings.startup_documents")),
        (
            NewTabLocation::UserProfile,
            t!("settings.startup_user_profile"),
        ),
        (NewTabLocation::Custom, t!("settings.startup_custom")),
    ];
    let custom = prefs.location == NewTabLocation::Custom;
    let (combo_changed, path_changed) = SettingRow::new(&t!("settings.new_tab_location"))
        .icon(SettingsIcon::Folder)
        .show_with_body(
            ui,
            |ui| {
                let mut changed = false;
                let selected = choices
                    .iter()
                    .find(|(value, _)| *value == prefs.location)
                    .unwrap();
                egui::ComboBox::from_id_salt("new_tab_location")
                    .popup_style(crate::ui::theme::stable_menu_rows.into())
                    .selected_text(selected.1.as_ref())
                    .show_ui(ui, |ui| {
                        for (value, label) in &choices {
                            changed |= ui
                                .selectable_value(&mut prefs.location, *value, label.as_ref())
                                .changed();
                        }
                    });
                changed
            },
            |ui| custom && super::startup_date_settings::custom_folder(ui, &mut prefs.custom_path),
        );
    combo_changed || path_changed
}

pub fn render_activate_row(ui: &mut egui::Ui, prefs: &mut TabPreferences) -> bool {
    let title = t!("settings.activate_new_tabs");
    let (changed, ()) = SettingRow::new(&title)
        .icon(SettingsIcon::Tabs)
        .description(&t!("settings.activate_new_tabs_description"))
        .show_with_body(
            ui,
            |ui| settings_ui::toggle_switch(ui, &mut prefs.activate_new_tabs, &title).changed(),
            |ui| settings_ui::hint(ui, &t!("settings.activate_new_tabs_ctrl_hint")),
        );
    changed
}

pub fn render_archives_row(ui: &mut egui::Ui, prefs: &mut TabPreferences) -> bool {
    let choices = [
        (
            ArchiveOpenMode::CurrentTab,
            t!("settings.archive_open_current_tab"),
        ),
        (ArchiveOpenMode::NewTab, t!("settings.archive_open_new_tab")),
        (
            ArchiveOpenMode::DefaultApp,
            t!("settings.archive_open_default_app"),
        ),
    ];
    SettingRow::new(&t!("settings.archive_open_mode"))
        .icon(SettingsIcon::Archive)
        .description(&t!("settings.archive_open_mode_description"))
        .show(ui, |ui| {
            let mut changed = false;
            let selected = choices
                .iter()
                .find(|(value, _)| *value == prefs.archive_open)
                .unwrap();
            egui::ComboBox::from_id_salt("archive_open_mode")
                .popup_style(crate::ui::theme::stable_menu_rows.into())
                .selected_text(selected.1.as_ref())
                .show_ui(ui, |ui| {
                    for (value, label) in &choices {
                        changed |= ui
                            .selectable_value(&mut prefs.archive_open, *value, label.as_ref())
                            .changed();
                    }
                });
            changed
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_applicable_tab_preferences_appear_in_settings() {
        let ctx = settings_ui::context_with_icon_font();
        for (vertical, compact) in [(false, false), (true, false), (true, true), (false, true)] {
            let mut layout = TabLayout {
                vertical,
                compact,
                expand_on_hover: true,
                ..Default::default()
            };
            let output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(480.0);
                settings_ui::Group::new(&t!("settings.group_startup_tabs")).show(ui, |card| {
                    assert!(!render_layout_rows(card, &mut layout));
                });
            });
            for (key, visible) in [
                ("settings.tab_orientation", true),
                ("settings.vertical_tabs_placement", vertical),
                ("settings.vertical_tabs_mode", vertical),
                ("settings.tabs_expand_on_hover", vertical && compact),
            ] {
                let label = t!(key);
                let present = output
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == label));
                assert_eq!(present, visible, "{key}: {layout:?}");
            }
            assert!(layout.expand_on_hover);
        }
    }

    #[test]
    fn ctrl_hint_has_its_own_translation_in_every_supported_language() {
        for locale in ["en", "pt-BR", "el", "ru", "zh-CN"] {
            let description =
                rust_i18n::t!("settings.activate_new_tabs_description", locale = locale);
            let hint = rust_i18n::t!("settings.activate_new_tabs_ctrl_hint", locale = locale);
            assert!(!description.contains("Ctrl"), "{locale}");
            assert!(hint.contains("Ctrl"), "{locale}");
            assert!(!hint.contains("activate_new_tabs_ctrl_hint"), "{locale}");
        }
    }
}
