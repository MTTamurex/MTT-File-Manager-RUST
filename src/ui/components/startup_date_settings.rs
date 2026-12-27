use crate::app::startup_location::StartupLocation;
use crate::app::ImageViewerApp;
use crate::domain::date_format::{date_format, set_date_format, DateFormat};
use crate::ui::components::settings_ui::{self, SettingRow, SettingsIcon};
use eframe::egui;
use rust_i18n::t;

pub fn render_startup_row(ui: &mut egui::Ui, app: &mut ImageViewerApp) -> bool {
    let choices = [
        (
            StartupLocation::PreviousSession,
            t!("settings.startup_previous_session"),
        ),
        (StartupLocation::Computer, t!("settings.startup_computer")),
        (StartupLocation::Documents, t!("settings.startup_documents")),
        (
            StartupLocation::UserProfile,
            t!("settings.startup_user_profile"),
        ),
        (StartupLocation::Custom, t!("settings.startup_custom")),
    ];
    let custom = app.startup_location == StartupLocation::Custom;
    let (combo_changed, path_changed) = SettingRow::new(&t!("settings.startup_location"))
        .icon(SettingsIcon::Home)
        .description(&t!("settings.startup_location_description"))
        .show_with_body(
            ui,
            |ui| {
                let mut changed = false;
                let selected = choices
                    .iter()
                    .find(|(value, _)| *value == app.startup_location)
                    .unwrap();
                egui::ComboBox::from_id_salt("startup_location")
                    .popup_style(crate::ui::theme::stable_menu_rows.into())
                    .selected_text(selected.1.as_ref())
                    .show_ui(ui, |ui| {
                        for (value, label) in &choices {
                            changed |= ui
                                .selectable_value(&mut app.startup_location, *value, label.as_ref())
                                .changed();
                        }
                    });
                changed
            },
            |ui| custom && custom_folder(ui, &mut app.startup_custom_path),
        );
    combo_changed || path_changed
}

/// Chosen folder and the button that picks it, shown under a location row
/// set to "Custom". Returns true when a folder was picked.
pub(crate) fn custom_folder(ui: &mut egui::Ui, path: &mut String) -> bool {
    ui.add_space(4.0);
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        if ui.button(t!("settings.startup_choose_folder")).clicked() {
            if let Some(picked) = rfd::FileDialog::new().pick_folder() {
                *path = picked.to_string_lossy().into_owned();
                changed = true;
            }
        }
        if path.is_empty() {
            settings_ui::hint(ui, &t!("settings.startup_no_folder"));
        } else {
            ui.label(path.as_str());
        }
    });
    changed
}

pub(super) const DATE_FORMAT_LABELS: [&str; 3] = ["DD/MM/YYYY", "MM/DD/YYYY", "YYYY-MM-DD"];

pub fn render_date_format_row(ui: &mut egui::Ui, app: &mut ImageViewerApp) -> bool {
    SettingRow::new(&t!("settings.date_format"))
        .icon(SettingsIcon::Calendar)
        .description(&t!("settings.date_format_description"))
        .stacked(ui, |ui| {
            let old = date_format();
            let formats = [
                DateFormat::DayMonthYear,
                DateFormat::MonthDayYear,
                DateFormat::YearMonthDay,
            ];
            let selected = formats
                .iter()
                .position(|format| *format == old)
                .unwrap_or(0);
            let Some(index) = settings_ui::segmented_choice(ui, &DATE_FORMAT_LABELS, selected)
            else {
                return false;
            };
            let new = formats[index];
            if new == old {
                return false;
            }
            crate::ui::global_search_overlay::date_filter::reformat_search_dates(
                &mut app.global_search,
                new,
            );
            set_date_format(new);
            true
        })
}
