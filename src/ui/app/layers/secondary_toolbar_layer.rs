use crate::app::explorer_preferences::ExplorerPreferences;
use crate::app::ImageViewerApp;
use crate::ui::{theme, toolbar::layout_buttons};
use eframe::egui;
use rust_i18n::t;

mod actions;
use crate::app::column_state::choices as column_options;
mod criteria_menu;
mod grid_button;
mod group_controls;
pub(super) mod integrated;
mod lock_button;
mod quick_sort;
mod sort_controls;
mod view_zoom_controls;

const ITEM_GAP: f32 = 12.0;
const DETAILS_WIDTH: f32 = 28.0;

fn details_button(
    ui: &mut egui::Ui,
    svg: &mut crate::ui::svg_icons::SvgIconManager,
    visible: bool,
    shortcuts: &crate::app::shortcuts::ShortcutBindings,
) -> egui::Response {
    let tooltip = format!(
        "{} ({})",
        if visible {
            t!("toolbar.hide_details_panel")
        } else {
            t!("toolbar.show_details_panel")
        },
        shortcuts.label(crate::app::shortcuts::ShortcutAction::TogglePreviewPanel)
    );
    let mut details = ui.new_child(
        egui::UiBuilder::new().id_salt("command_details").max_rect(
            ui.max_rect()
                .with_min_x(ui.max_rect().right() - DETAILS_WIDTH),
        ),
    );
    crate::ui::widgets::toggle_icon_button(
        &mut details,
        svg,
        theme::ICON_DETAILS,
        visible,
        &tooltip,
    )
}

fn command_group(ui: &mut egui::Ui, app: &mut ImageViewerApp) -> egui::Ui {
    let button = details_button(
        ui,
        &mut app.svg_icon_manager,
        app.show_preview_panel,
        &app.shortcuts,
    );
    let center = ui
        .available_rect_before_wrap()
        .with_max_x(button.rect.left() - ITEM_GAP);
    handle_details_button(app, button);
    let mut commands = ui.new_child(egui::UiBuilder::new().max_rect(center));
    commands.shrink_clip_rect(center);
    commands
}

fn handle_details_button(app: &mut ImageViewerApp, button: egui::Response) {
    if button.clicked() {
        app.toggle_preview_panel();
    }
    button.context_menu(|ui| {
        let mut autohide = app.explorer_preferences.autohide_preview_panel;
        if ui
            .checkbox(&mut autohide, t!("toolbar.auto_hide"))
            .clicked()
        {
            app.toggle_preview_panel_autohide();
            ui.close();
        }
    });
}

#[cfg(test)]
mod menu_tests;

fn criteria_menu_height(ui: &egui::Ui) -> f32 {
    (ui.ctx().content_rect().height() * 0.6).min(360.0)
}

fn menu_popup_style(style: &mut egui::Style) {
    theme::stable_menu_rows(style);
    // Floating bars otherwise share their expanded hit target with menu rows.
    // Reserve a lane only when the ComboBox actually needs to scroll.
    let scroll = &mut style.spacing.scroll;
    scroll.floating_allocated_width = scroll.bar_width + 4.0;
    scroll.dormant_handle_opacity = 0.4;
}

fn command_bar_panel(ui: &mut egui::Ui, prefs: &ExplorerPreferences) -> Option<egui::Panel> {
    if !prefs.shows_traditional_command_bar() {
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
                let sidebar_button = layout_buttons::sidebar_button(
                    ui,
                    &mut app.svg_icon_manager,
                    app.explorer_preferences.sidebar_mode,
                    &app.shortcuts,
                );
                if sidebar_button.clicked() {
                    app.cycle_sidebar_mode();
                }

                ui.add_space(ITEM_GAP);
                let ui = &mut command_group(ui, app);
                let action_button_count = if app.navigation_state.is_recycle_bin_view {
                    8.0
                } else {
                    7.0
                };
                let show_media_play_button = app.should_show_secondary_toolbar_media_play_button();
                let group_text = group_controls::selected_text(app);
                let reserved = quick_sort::other_controls_width(
                    ui,
                    action_button_count,
                    show_media_play_button,
                    &group_text,
                );
                let quick = quick_sort::prepare(ui, app, reserved);
                // The ordinary selector uses a direction button and a dropdown.
                let content_width = quick
                    .as_ref()
                    .map_or(reserved + 30.0 + ITEM_GAP + 110.0, |bar| bar.row_width);
                let left_pad = ((ui.available_width() - content_width) * 0.5).max(0.0);
                // Keep both panel toggles reachable when translated controls overflow.
                ui.style_mut().always_scroll_the_only_direction = true;
                ui.spacing_mut().scroll.bar_width = 3.0;
                let action = egui::ScrollArea::horizontal()
                    .id_salt("command_tools")
                    .auto_shrink([false, false])
                    .min_scrolled_width(0.0)
                    .show(ui, |ui| {
                        ui.add_space(left_pad);
                        ui.spacing_mut().item_spacing = egui::vec2(ITEM_GAP, 0.0);
                        let action = actions::render_action_buttons(ui, app);
                        ui.separator();
                        sort_controls::render_sort_controls(ui, app, quick);
                        group_controls::render(ui, app, group_text);
                        ui.separator();
                        lock_button::show(ui, app);
                        ui.separator();
                        view_zoom_controls::render_view_and_zoom_controls(ui, app);
                        action
                    })
                    .inner;
                actions::execute_action(action, app);
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::explorer_preferences::CommandBarLayout::{Integrated, Traditional};

    #[test]
    fn details_keeps_the_rightmost_target_at_all_command_bar_widths() {
        use egui::{pos2, vec2, Event, PointerButton};
        let ctx = crate::ui::components::settings_ui::context_with_icon_font();
        let mut svg = Default::default();
        let shortcuts = Default::default();
        for width in [400.0, 800.0, 1920.0] {
            let hit = pos2(width - 22.0, 23.0);
            let mut clicks = 0;
            for pressed in [None, Some(true), Some(false)] {
                let mut input = egui::RawInput::default();
                input.events.push(Event::PointerMoved(hit));
                if let Some(pressed) = pressed {
                    input.events.push(Event::PointerButton {
                        pos: hit,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                let _ = ctx.run_ui(input, |ui| {
                    let rect = egui::Rect::from_min_size(pos2(8.0, 7.0), vec2(width - 16.0, 32.0));
                    let mut row = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(rect)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    let button = details_button(&mut row, &mut svg, true, &shortcuts);
                    assert_eq!(button.rect.right(), rect.right());
                    assert_eq!(button.rect.center(), hit);
                    clicks += usize::from(button.clicked());
                });
            }
            assert_eq!(clicks, 1);
        }
    }

    #[test]
    fn hiding_and_restoring_the_command_bar_reclaims_only_its_row() {
        let mut prefs = ExplorerPreferences::default();
        for (quick_access, scale) in [(false, 1.0), (true, 1.25), (false, 2.0), (true, 2.0)] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(scale);
            for (hidden, vertical, layout) in [
                (false, false, Traditional),
                (false, true, Traditional),
                (true, true, Traditional),
                (true, true, Integrated),
                (false, true, Integrated),
                (false, false, Integrated),
                (true, false, Integrated),
                (true, false, Traditional),
                (false, false, Traditional),
            ] {
                prefs.hide_command_bar = hidden;
                prefs.command_bar_layout = layout;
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
                    if !vertical {
                        egui::Panel::top("tabs").exact_size(36.0).show(ui, |_| {});
                    }
                    egui::Panel::top("address")
                        .exact_size(46.0)
                        .show(ui, |_| {});
                    if quick_access {
                        egui::Panel::top("quick_access")
                            .exact_size(34.0)
                            .show(ui, |_| {});
                    }
                    let mut expected = ui.available_rect_before_wrap();
                    if !hidden && layout == Traditional {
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
        for (frame, (hidden, layout)) in [
            (false, Traditional),
            (true, Traditional),
            (false, Traditional),
            (false, Integrated),
            (true, Integrated),
            (false, Traditional),
        ]
        .into_iter()
        .enumerate()
        {
            let prefs = ExplorerPreferences {
                hide_command_bar: hidden,
                command_bar_layout: layout,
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
