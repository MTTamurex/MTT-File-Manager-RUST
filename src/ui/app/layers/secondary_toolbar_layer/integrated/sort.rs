use super::super::{
    column_options,
    criteria_menu::{self, Action},
    sort_controls,
};
use super::popup::{icon_button, Menu, Page};
use crate::app::ImageViewerApp;
use crate::domain::file_entry::{GroupMode, SortMode, ViewMode};
use crate::ui::components::catalog_picker::criteria::GridPicker;
use eframe::egui;
use rust_i18n::t;

fn direction(menu: &mut Menu<'_>, descending: bool, enabled: bool) -> Option<bool> {
    let mut result = None;
    for (reverse, label) in [
        (false, t!("grouping.ascending")),
        (true, t!("grouping.descending")),
    ] {
        if menu.choice(&label, reverse == descending, enabled) && reverse != descending {
            result = Some(reverse);
        }
    }
    result
}

fn group(menu: &mut Menu<'_>, app: &mut ImageViewerApp) {
    let current = app.effective_group_mode();
    if app.current_folder_locked || app.navigation_state.is_computer_view {
        return;
    }
    let choice = menu.criteria(
        current,
        column_options::group_choices(app),
        |mode| match mode {
            GroupMode::Column(id) => Some(id),
            _ => None,
        },
    );
    menu.separator();
    let order = direction(menu, app.group_descending, current != GroupMode::None);
    match choice {
        Some(Action::Select(mode)) if mode != current => app.change_group_mode(mode),
        Some(Action::Remove(id)) => criteria_menu::remove(app, id),
        _ => {
            if let Some(descending) = order {
                app.change_group_direction(descending);
            }
        }
    }
}

fn criteria(menu: &mut Menu<'_>, app: &mut ImageViewerApp, current: SortMode) {
    let scope = column_options::scope(app);
    let favorites = app
        .quick_sort
        .buttons_for(app.view_mode, app.current_folder_locked);
    let buttons = if favorites.is_empty() {
        Vec::new()
    } else {
        column_options::quick_sort::button_choices(
            scope,
            &app.columns.preferences,
            &app.columns.catalog,
            favorites,
        )
    };
    // Keep the configured order and click-to-reverse behavior of quick buttons.
    // Built-in criteria omitted from the favorites remain available below them.
    let quick: rustc_hash::FxHashSet<_> = buttons.iter().map(|(mode, _)| *mode).collect();
    let remaining = column_options::sort_choices(app)
        .into_iter()
        .filter(|(mode, _)| !quick.contains(mode));
    let choices = buttons.into_iter().chain(remaining);
    match menu.criteria(current, choices, |mode| match mode {
        SortMode::Column(id) => Some(id),
        _ => None,
    }) {
        Some(Action::Select(mode)) if quick.contains(&mode) => app.click_sort_criterion(mode),
        Some(Action::Select(mode)) => app.change_sort_mode(mode),
        Some(Action::Remove(id)) => criteria_menu::remove(app, id),
        None => {}
    }
    if app.view_mode == ViewMode::Grid
        && menu.item(egui::Button::new(t!("settings.quick_sort_add")), true)
    {
        GridPicker::request(menu.ui.ctx(), scope);
    }
}

pub(super) fn show(menu: &mut Menu<'_>, app: &mut ImageViewerApp) {
    let unlocked = !app.current_folder_locked;
    if menu.page == Page::Group {
        return group(menu, app);
    }
    if menu.page == Page::Folders {
        for (position, label) in sort_controls::folder_positions() {
            if menu.choice(&label, app.folders_position == position, unlocked) {
                sort_controls::apply_folder_position(app, position);
            }
        }
        return;
    }
    let (current, descending) = app.effective_sort();
    if unlocked {
        criteria(menu, app, current);
    } else {
        // The locked criterion can refer to a column no longer in the catalog.
        menu.choice(
            &column_options::sort_label(current, &app.columns.catalog),
            true,
            false,
        );
    }
    menu.separator();
    if let Some(reverse) = direction(menu, descending, unlocked) {
        app.change_sort_direction(reverse);
    }
    menu.separator();
    let folders = sort_controls::folder_positions()
        .into_iter()
        .find(|(position, _)| app.folders_position == *position)
        .map(|(_, label)| label)
        .unwrap_or_default();
    let button = icon_button(
        menu.ui,
        &mut app.svg_icon_manager,
        "folder",
        &Page::Folders.label(),
    );
    menu.branch(Page::Folders, button, &folders, unlocked);
    let group = column_options::group_label(app.effective_group_mode(), &app.columns.catalog);
    let button = icon_button(
        menu.ui,
        &mut app.svg_icon_manager,
        "group",
        &Page::Group.label(),
    );
    menu.branch(
        Page::Group,
        button,
        &group,
        unlocked && !app.navigation_state.is_computer_view,
    );
}
