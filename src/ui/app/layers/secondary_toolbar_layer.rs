use crate::app::explorer_preferences::ExplorerPreferences;
use crate::app::operations::folder_lock_ops::is_lockable_view_path;
use crate::app::ImageViewerApp;
use crate::domain::folder_lock::FolderLockScope;
use crate::domain::special_paths::is_virtual_path;
use crate::ui::{theme, widgets};
use eframe::egui;

mod actions;
use crate::app::column_state::choices as column_options;
mod group_controls;
mod sort_controls;
mod view_zoom_controls;

#[cfg(test)]
mod menu_tests;

fn menu_popup_style(style: &mut egui::Style) {
    theme::stable_menu_rows(style);
    // Floating bars otherwise share their expanded hit target with menu rows.
    // Reserve a lane only when the ComboBox actually needs to scroll.
    let scroll = &mut style.spacing.scroll;
    scroll.floating_allocated_width = scroll.bar_width + 4.0;
}

fn command_bar_panel(ui: &mut egui::Ui, prefs: &ExplorerPreferences) -> Option<egui::Panel> {
    if prefs.hide_command_bar {
        // Match the child UI allocated by Panel::show so subsequent widgets keep their IDs.
        ui.skip_ahead_auto_ids(1);
        return None;
    }
    Some(
        egui::Panel::top("secondary_nav_bar")
            .show_separator_line(false)
            .exact_size(46.0),
    )
}

pub(crate) fn render_secondary_toolbar_layer(app: &mut ImageViewerApp, root_ui: &mut egui::Ui) {
    let Some(panel) = command_bar_panel(root_ui, &app.explorer_preferences) else {
        return;
    };
    let dark_mode = root_ui.visuals().dark_mode;
    let separator_color = theme::palette::border(
        root_ui.ctx(),
        if dark_mode {
            egui::Color32::from_rgb(80, 80, 80)
        } else {
            egui::Color32::from_rgb(210, 210, 210)
        },
    );

    panel
        .frame(egui::Frame {
            fill: theme::effects::surface(
                root_ui.ctx(),
                if dark_mode {
                    egui::Color32::from_rgb(45, 45, 45)
                } else {
                    egui::Color32::WHITE
                },
            ),
            inner_margin: egui::Margin {
                left: 8,
                right: 8,
                top: 7,
                bottom: 7,
            },
            ..Default::default()
        })
        .show(root_ui, |ui| {
            // The bar's own bottom edge, below its padding, so the controls
            // sit midway between this line and the one above the bar.
            let rect = ui.max_rect();
            ui.painter().hline(
                rect.x_range(),
                rect.bottom() + 7.0 - 0.5,
                egui::Stroke::new(1.0, separator_color),
            );

            // One row as tall as the bar, so every control is centred on the
            // same line whatever its height (ui.horizontal grows as taller
            // controls are added and centres the earlier ones on less).
            let row = egui::Layout::left_to_right(egui::Align::Center);
            ui.allocate_ui_with_layout(ui.available_size(), row, |ui| {
                let sidebar_mode = app.explorer_preferences.sidebar_mode;
                // Same size and column as the compact sidebar's icons, in
                // every mode, so the button never moves under the pointer.
                let toggle_icon_size = crate::ui::sidebar::COMPACT_ICON_SIZE;
                let toggle_padding = 1.0;
                let toggle_lead = crate::ui::sidebar::ICON_CENTER_X
                    - ui.max_rect().left()
                    - toggle_icon_size / 2.0
                    - toggle_padding;
                let toggle_button_width = toggle_lead + toggle_icon_size + toggle_padding * 2.0;
                let toggle_gap = 12.0;
                let sidebar_tooltip = format!(
                    "{} ({})",
                    rust_i18n::t!(
                        "secondary_toolbar.sidebar_mode",
                        current = sidebar_mode.label(),
                        next = sidebar_mode.next().label()
                    ),
                    app.shortcuts
                        .label(crate::app::shortcuts::ShortcutAction::ToggleLeftSidebar)
                );

                ui.add_space(toggle_lead);
                let sidebar_button = widgets::toggle_icon_button_sized(
                    ui,
                    &mut app.svg_icon_manager,
                    "sidebar_left_panel",
                    sidebar_mode.is_docked(),
                    &sidebar_tooltip,
                    toggle_icon_size,
                    toggle_padding,
                    1.0,
                );
                if sidebar_button.clicked() {
                    app.cycle_sidebar_mode();
                }

                ui.add_space(toggle_gap);

                let action_button_count = if app.navigation_state.is_recycle_bin_view {
                    8.0
                } else {
                    7.0
                };
                let show_media_play_button = app.should_show_secondary_toolbar_media_play_button();
                let separator_count = if show_media_play_button { 5.0 } else { 4.0 };
                let total_item_count =
                    action_button_count + if show_media_play_button { 14.0 } else { 12.0 };
                let gap_count = total_item_count - 1.0;
                // Includes action buttons, sort controls, the folder-position menu,
                // lock, view buttons, the global-search button, and an optional
                // standalone media-player button for selected audio/video files.
                let content_width = action_button_count * 28.0
                    + 30.0
                    + 110.0
                    + 180.0
                    + sort_controls::FOLDERS_POSITION_MENU_WIDTH
                    + 28.0
                    + 3.0 * 28.0
                    + 28.0
                    + if show_media_play_button { 28.0 } else { 0.0 }
                    + separator_count * 8.0
                    + gap_count * 12.0;
                let reserved_left_width = toggle_button_width + toggle_gap;
                let total_available = ui.available_width() + reserved_left_width;
                let command_group_left_shift = 56.0;
                let left_pad = ((total_available - content_width) / 2.0
                    - reserved_left_width
                    - 8.0
                    - command_group_left_shift)
                    .max(0.0);
                ui.add_space(left_pad);

                ui.spacing_mut().item_spacing = egui::vec2(12.0, 0.0);

                let action = actions::render_action_buttons(ui, app);
                ui.separator();
                sort_controls::render_sort_controls(ui, app);
                ui.separator();
                render_lock_button(ui, app);
                ui.separator();
                view_zoom_controls::render_view_and_zoom_controls(ui, app);
                actions::execute_action(action, app);
            });
        });
}

/// Render the folder lock toggle button (padlock icon).
fn render_lock_button(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    let is_locked = app.current_folder_locked;
    let path = app.navigation_state.current_path.clone();
    let is_lockable = is_lockable_view_path(&path);

    if !is_lockable {
        // Disabled state — render a grayed-out lock icon with no interaction
        ui.scope(|ui| {
            ui.disable();
            let _ = widgets::toggle_icon_button(
                ui,
                &mut app.svg_icon_manager,
                "lock_open",
                false,
                &rust_i18n::t!("secondary_toolbar.lock_unavailable"),
            );
        });
        return;
    }

    let resolved = app.current_folder_lock_resolution();
    let is_inherited = resolved
        .as_ref()
        .is_some_and(|resolved| resolved.source_path != path);
    let icon_name = if is_locked { "lock" } else { "lock_open" };
    let tooltip = if let Some(resolved) = resolved.as_ref().filter(|_| is_inherited) {
        rust_i18n::t!(
            "secondary_toolbar.lock_inherited_from",
            path = resolved.source_path.as_str()
        )
        .to_string()
    } else if is_locked {
        rust_i18n::t!("secondary_toolbar.locked").to_string()
    } else {
        rust_i18n::t!("secondary_toolbar.lock_folder").to_string()
    };

    let response = widgets::toggle_icon_button(
        ui,
        &mut app.svg_icon_manager,
        icon_name,
        is_locked,
        &tooltip,
    );
    let popup_id = ui.make_persistent_id("folder_lock_menu");

    let mut action = None;
    egui::Popup::menu(&response)
        .id(popup_id)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
        .show(|ui| {
            ui.set_min_width(260.0);
            if let Some(resolved) = resolved.as_ref().filter(|_| is_inherited) {
                ui.label(rust_i18n::t!(
                    "secondary_toolbar.lock_inherited_from",
                    path = resolved.source_path.as_str()
                ));
                ui.small(rust_i18n::t!("secondary_toolbar.lock_inherited_hint"));
                return;
            }

            let local_scope = resolved.as_ref().map(|resolved| resolved.lock.scope);
            if ui
                .selectable_label(
                    local_scope == Some(FolderLockScope::CurrentFolder),
                    rust_i18n::t!("secondary_toolbar.lock_current_folder"),
                )
                .clicked()
            {
                action = Some(Some(FolderLockScope::CurrentFolder));
            }

            if !is_virtual_path(&path)
                && ui
                    .selectable_label(
                        local_scope == Some(FolderLockScope::Descendants),
                        rust_i18n::t!("secondary_toolbar.lock_with_descendants"),
                    )
                    .clicked()
            {
                action = Some(Some(FolderLockScope::Descendants));
            }

            if local_scope.is_some() {
                ui.separator();
                if ui
                    .button(rust_i18n::t!("secondary_toolbar.unlock_folder"))
                    .clicked()
                {
                    action = Some(None);
                }
            }
        });

    let changed = match action {
        Some(Some(scope)) => app.set_current_folder_lock(scope),
        Some(None) => app.remove_current_folder_lock(),
        None => false,
    };
    if changed {
        app.filter_items();
        app.sort_items();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hiding_and_restoring_the_command_bar_reclaims_only_its_row() {
        let mut prefs = ExplorerPreferences::default();
        for (quick_access, scale) in [(false, 1.0), (true, 1.25), (false, 2.0), (true, 2.0)] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(scale);
            for hidden in [false, true, false] {
                prefs.hide_command_bar = hidden;
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(800.0, 520.0) / scale,
                    )),
                    ..Default::default()
                };
                let _ = ctx.run_ui(input, |ui| {
                    egui::Panel::bottom("status")
                        .exact_size(24.0)
                        .show(ui, |_| {});
                    egui::Panel::top("tabs").exact_size(36.0).show(ui, |_| {});
                    egui::Panel::top("address")
                        .exact_size(46.0)
                        .show(ui, |_| {});
                    if quick_access {
                        egui::Panel::top("quick_access")
                            .exact_size(34.0)
                            .show(ui, |_| {});
                    }
                    let mut expected = ui.available_rect_before_wrap();
                    if !hidden {
                        expected.min.y += 46.0;
                    }
                    if let Some(panel) = command_bar_panel(ui, &prefs) {
                        panel.show(ui, |_| {});
                    }
                    assert_eq!(ui.available_rect_before_wrap(), expected);
                });
            }
        }
    }

    #[test]
    fn toggling_the_command_bar_keeps_focus_on_the_same_sidebar_row() {
        let ctx = egui::Context::default();
        for (frame, hidden) in [false, true, false].into_iter().enumerate() {
            let prefs = ExplorerPreferences {
                hide_command_bar: hidden,
                ..Default::default()
            };
            let _ = ctx.run_ui(Default::default(), |ui| {
                if let Some(panel) = command_bar_panel(ui, &prefs) {
                    panel.show(ui, |_| {});
                }
                egui::Panel::left("sidebar").show(ui, |ui| {
                    let (_, row) = crate::ui::sidebar::allocate_sidebar_viewport_row(
                        ui,
                        200.0,
                        32.0,
                        egui::Sense::click(),
                    );
                    if frame == 0 {
                        row.request_focus();
                    } else {
                        assert!(row.has_focus(), "hidden: {hidden}");
                    }
                });
            });
        }
    }
}
