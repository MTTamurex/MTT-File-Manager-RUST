use crate::app::explorer_preferences::ListColumnSizeMode;
use crate::app::sidebar_mode::SidebarMode;
use crate::app::tab_preferences::TabPreferences;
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

fn folder_typing_row(ui: &mut egui::Ui, type_to_search: &mut bool) -> bool {
    let select = t!("settings.folder_typing_select");
    let search = t!("settings.folder_typing_search");
    let (selected, description) = if *type_to_search {
        (&search, t!("settings.folder_typing_search_description"))
    } else {
        (&select, t!("settings.folder_typing_select_description"))
    };
    SettingRow::new(&t!("settings.folder_typing"))
        .icon(SettingsIcon::Keyboard)
        .description(&description)
        .show(ui, |ui| {
            let previous = *type_to_search;
            egui::ComboBox::from_id_salt("folder_typing")
                .popup_style(crate::ui::theme::stable_menu_rows.into())
                .selected_text(selected.as_ref())
                .show_ui(ui, |ui| {
                    ui.selectable_value(type_to_search, false, select.as_ref());
                    ui.selectable_value(type_to_search, true, search.as_ref());
                });
            *type_to_search != previous
        })
}

fn archive_group(ui: &mut egui::Ui, prefs: &mut TabPreferences) -> bool {
    Group::new(&t!("settings.group_archives")).show(ui, |card| {
        card.row(|ui| super::tab_settings::render_archives_row(ui, prefs))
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
    let (list_changed, sidebar_changed) =
        Group::new(&t!("settings.group_lists_sidebar")).show(ui, |card| {
            let typing = card.row(|ui| folder_typing_row(ui, &mut prefs.type_to_search));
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
            (typing || preview, sidebar || sidebar_mode)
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

    let archives_changed = archive_group(ui, &mut app.tab_preferences);

    if sidebar_changed {
        ui.ctx().request_repaint();
    }
    if mode_changed && !matches!(mode, ListColumnSizeMode::RememberPerFolder) {
        app.pending_list_column_autofit = true;
        if let Some(panel) = app.dual_panel_inactive_state.as_mut() {
            panel.pending_list_column_autofit = true;
        }
    }
    if mode_changed || list_changed || sidebar_changed || autohide_changed || archives_changed {
        app.explorer_preferences.column_size_mode = mode;
        app.save_preferences();
        app.save_preferences_async();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tab_preferences::{ArchiveOpenMode, NewTabLocation};

    fn picker<T>(row: fn(&mut egui::Ui, &mut T) -> bool) -> impl Fn(&mut T, &str) -> bool {
        let ctx = settings_ui::context_with_icon_font();
        let draw = move |value: &mut T, events| {
            let mut changed = false;
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(520.0, 300.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| changed |= row(ui, value),
            );
            (output, changed)
        };
        move |value, label| {
            let (output, _) = draw(value, vec![]);
            let pos = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .expect("visible picker option");
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            draw(value, vec![egui::Event::PointerMoved(pos), button(true)]);
            draw(value, vec![button(false)]).1
        }
    }

    #[test]
    fn folder_typing_picker_switches_between_selection_and_local_search() {
        let click = picker(folder_typing_row);
        let mut search = false;
        let select_label = t!("settings.folder_typing_select");
        let search_label = t!("settings.folder_typing_search");
        assert!(!click(&mut search, &select_label));
        assert!(click(&mut search, &search_label));
        assert!(search);
        assert!(!click(&mut search, &search_label));
        assert!(click(&mut search, &select_label));
        assert!(!search);
    }

    #[test]
    fn archive_picker_changes_only_the_archive_preference() {
        let click = picker(archive_group);
        let mut prefs = TabPreferences {
            location: NewTabLocation::Computer,
            reuse_open_tabs: true,
            ..Default::default()
        };
        assert!(!click(&mut prefs, &t!("settings.archive_open_current_tab")));
        assert!(click(&mut prefs, &t!("settings.archive_open_default_app")));
        assert_eq!(prefs.archive_open, ArchiveOpenMode::DefaultApp);
        assert_eq!(prefs.location, NewTabLocation::Computer);
        assert!(prefs.reuse_open_tabs);
        let saved = std::collections::HashMap::from([(
            "archive_open_mode".into(),
            prefs.archive_open.preference_value().into(),
        )]);
        assert_eq!(
            TabPreferences::load(&saved).archive_open,
            prefs.archive_open
        );
    }
}
