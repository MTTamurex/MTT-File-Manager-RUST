use super::column_options;
use crate::app::ImageViewerApp;
use crate::domain::file_entry::GroupMode;
use eframe::egui;
use rust_i18n::t;

pub(super) fn render(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    let unavailable = app.current_folder_locked || app.navigation_state.is_computer_view;
    ui.scope(|ui| {
        if unavailable {
            ui.disable();
        }
        let mut choices = vec![
            (
                GroupMode::None,
                t!("secondary_toolbar.group_none").to_string(),
            ),
            (
                GroupMode::Name,
                t!("secondary_toolbar.group_name").to_string(),
            ),
            (
                GroupMode::Date,
                t!("secondary_toolbar.group_date").to_string(),
            ),
            (
                GroupMode::Type,
                t!("secondary_toolbar.group_type").to_string(),
            ),
            (
                GroupMode::Size,
                t!("secondary_toolbar.group_size").to_string(),
            ),
        ];
        choices.extend(
            column_options::for_app(app)
                .into_iter()
                .map(|(id, label)| (GroupMode::Column(id), label)),
        );
        let selected = choices
            .iter()
            .find(|(mode, _)| *mode == app.group_mode)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| match app.group_mode {
                GroupMode::Column(id) => column_options::label(id, &app.columns.catalog),
                _ => t!("secondary_toolbar.group_none").to_string(),
            });
        super::sort_controls::center_dropdown(ui);
        egui::ComboBox::from_id_salt("group_mode_secondary")
            .popup_style(super::menu_popup_style.into())
            .width(140.0)
            .selected_text(format!(
                "{}: {}",
                t!("secondary_toolbar.group_by"),
                selected
            ))
            .show_ui(ui, |ui| {
                for (mode, label) in choices {
                    if ui.selectable_label(app.group_mode == mode, label).clicked() {
                        app.change_group_mode(mode);
                    }
                }
            });
        let direction = if app.group_descending {
            "\u{2193}"
        } else {
            "\u{2191}"
        };
        let reversible = app.group_mode != GroupMode::None;
        let reverse = ui
            .add_enabled_ui(reversible, |ui| {
                super::sort_controls::direction_button(
                    ui,
                    direction,
                    &t!("secondary_toolbar.reverse_group_order"),
                )
            })
            .inner;
        if reverse.clicked() {
            app.change_group_direction(!app.group_descending);
        }
    });
}
