use super::grid_button;
use crate::app::ImageViewerApp;
use crate::domain::file_entry::ViewMode;
use crate::ui::theme;
use crate::ui::toolbar::layout_buttons;
use crate::ui::widgets;
use eframe::egui;
use rust_i18n::t;

pub(super) fn render_view_and_zoom_controls(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    let locked = app.current_folder_locked;
    let layout = app.effective_grid_preferences().layout;
    let mut requested_mode = None;
    let mut requested_layout = None;

    ui.scope(|ui| {
        if locked {
            ui.disable();
        }
        let svg_manager = &mut app.svg_icon_manager;
        if widgets::toggle_icon_button(
            ui,
            svg_manager,
            theme::ICON_VIEW_DETAILS,
            matches!(app.view_mode, ViewMode::List),
            &t!("secondary_toolbar.details"),
        )
        .clicked()
            && !matches!(app.view_mode, ViewMode::List)
        {
            requested_mode = Some(ViewMode::List);
        }

        if widgets::toggle_icon_button(
            ui,
            svg_manager,
            theme::ICON_VIEW_COLUMNS,
            matches!(app.view_mode, ViewMode::ColumnList),
            &t!("secondary_toolbar.column_list"),
        )
        .clicked()
            && !matches!(app.view_mode, ViewMode::ColumnList)
        {
            requested_mode = Some(ViewMode::ColumnList);
        }

        match grid_button::show(
            ui,
            svg_manager,
            app.view_mode,
            layout,
            app.navigation_state.is_computer_view,
        ) {
            Some(grid_button::Action::Activate) => requested_mode = Some(ViewMode::Grid),
            Some(grid_button::Action::Choose(layout)) => requested_layout = Some(layout),
            None => {}
        }

        if widgets::toggle_icon_button(
            ui,
            svg_manager,
            theme::ICON_VIEW_MILLER,
            matches!(app.view_mode, ViewMode::Miller),
            &t!("secondary_toolbar.miller_columns"),
        )
        .clicked()
            && !matches!(app.view_mode, ViewMode::Miller)
        {
            requested_mode = Some(ViewMode::Miller);
        }
    });

    if let Some(layout) = requested_layout {
        app.choose_grid_layout(layout);
    } else if let Some(mode) = requested_mode {
        app.change_view_mode(mode);
    }

    ui.separator();

    dual_panel(ui, app);
    ui.separator();
    global_search(ui, app);

    if app.should_show_secondary_toolbar_media_play_button() {
        ui.separator();

        if widgets::icon_button(
            ui,
            &mut app.svg_icon_manager,
            "play",
            &t!("secondary_toolbar.open_selected_media_window"),
            None,
        )
        .clicked()
        {
            super::actions::execute_action(super::actions::SecAction::PlayMedia, app);
        }
    }
}

pub(super) fn dual_panel(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    if layout_buttons::dual_panel_button(
        ui,
        &mut app.svg_icon_manager,
        app.dual_panel_enabled,
        &app.shortcuts,
    )
    .clicked()
    {
        app.dual_panel_toggle();
    }
}

pub(super) fn global_search(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    if widgets::toggle_icon_button(
        ui,
        &mut app.svg_icon_manager,
        "search_computer",
        app.global_search.active,
        &t!("secondary_toolbar.global_search"),
    )
    .clicked()
    {
        app.toggle_global_search();
    }
}
