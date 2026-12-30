use super::column_options;
use super::criteria_menu::{self, Action};
use crate::app::ImageViewerApp;
use crate::domain::file_entry::GroupMode;
use crate::domain::list_columns::ColumnLayout;
use eframe::egui;
use rust_i18n::t;

pub(super) const MIN_WIDTH: f32 = 140.0;

pub(super) fn selected_text(app: &ImageViewerApp) -> String {
    format!(
        "{}: {}",
        t!("secondary_toolbar.group_by"),
        column_options::group_label(app.effective_group_mode(), &app.columns.catalog)
    )
}

pub(super) fn render(ui: &mut egui::Ui, app: &mut ImageViewerApp, selected: String) {
    let current = app.effective_group_mode();
    if app.current_folder_locked {
        let direction = (current != GroupMode::None).then_some(app.group_descending);
        super::sort_controls::locked_label(ui, selected, direction, 180.0);
        return;
    }
    ui.scope(|ui| {
        if app.navigation_state.is_computer_view {
            ui.disable();
        }
        let layout = app.columns.preferences.layout(column_options::scope(app));
        match dropdown(ui, selected, current, layout, || {
            column_options::group_choices(app)
        }) {
            Some(Action::Select(mode)) => app.change_group_mode(mode),
            Some(Action::Remove(id)) => criteria_menu::remove(app, id),
            None => {}
        }
        let reversible = current != GroupMode::None;
        let direction = if reversible && app.group_descending {
            "\u{2193}"
        } else {
            "\u{2191}"
        };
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

pub(super) fn dropdown(
    ui: &mut egui::Ui,
    selected: String,
    current: GroupMode,
    layout: &ColumnLayout,
    choices: impl FnOnce() -> Vec<(GroupMode, String)>,
) -> Option<Action<GroupMode>> {
    criteria_menu::combo_box(ui, "group_mode_secondary", layout)
        .width(MIN_WIDTH)
        .selected_text(selected)
        .show_ui(ui, |ui| {
            criteria_menu::rows(ui, current, choices(), |mode| match mode {
                GroupMode::Column(id) => Some(id),
                _ => None,
            })
        })
        .inner
        .flatten()
}

#[cfg(test)]
mod tests;
