//! The query field (with its clear button and regex toggle) and the button
//! that shows or hides the advanced filter panel.

use super::layout::{CONTROL_RADIUS, SEARCH_HEIGHT};
use super::query_dispatch;
use super::{engine_picker, keyboard, saved_searches};
use crate::app::global_search_state::{GlobalSearchInteractionTarget, RegexSearchError};
use crate::app::state::ImageViewerApp;
use crate::application::context_menu::ContextMenuOrigin;
use crate::ui::components::settings_ui::{self, SettingsIcon};
use crate::ui::theme;
use eframe::egui::{self, Rect, RichText, Stroke, StrokeKind};
use mtt_search_protocol::search_pattern::SearchMode;
use rust_i18n::t;

const ICON_SIZE: f32 = 16.0;
const INNER_BUTTON: f32 = 26.0;
const GAP: f32 = 8.0;

/// Returns the text field's response so the caller can release its focus.
/// `panel_fits` is false when the window is too narrow to show the panel.
pub(super) fn render(
    ui: &mut egui::Ui,
    app: &mut ImageViewerApp,
    panel_fits: bool,
) -> egui::Response {
    let colors = theme::settings_colors(ui.ctx());
    let filters_width = filters_button_width(ui, app);
    let (row, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), SEARCH_HEIGHT),
        egui::Sense::hover(),
    );
    let filters_rect =
        Rect::from_min_max(egui::pos2(row.right() - filters_width, row.top()), row.max);
    let save_width = saved_searches::save_width(ui, row.width() - filters_width - 2.0 * GAP);
    let save_rect = Rect::from_min_size(
        egui::pos2(filters_rect.left() - GAP - save_width, row.top()),
        egui::vec2(save_width, row.height()),
    );
    let field = Rect::from_min_max(
        row.min,
        egui::pos2((save_rect.left() - GAP).max(row.left() + 1.0), row.bottom()),
    );

    let container = ui.interact(
        field,
        ui.id().with("global_search_field"),
        egui::Sense::click(),
    );
    let regex_enabled = app.global_search.search_mode == SearchMode::Regex;
    let has_text = !app.global_search.query.is_empty();
    let center_y = field.center().y;
    let regex_rect = Rect::from_center_size(
        egui::pos2(field.right() - 6.0 - INNER_BUTTON / 2.0, center_y),
        egui::Vec2::splat(INNER_BUTTON),
    );
    let clear_rect = Rect::from_center_size(
        egui::pos2(regex_rect.left() - 2.0 - INNER_BUTTON / 2.0, center_y),
        egui::Vec2::splat(INNER_BUTTON),
    );
    let text_left = field.left() + 10.0 + ICON_SIZE + 8.0;
    let text_right = if has_text {
        clear_rect.left()
    } else {
        regex_rect.left()
    } - 4.0;
    let text_rect = Rect::from_min_max(
        egui::pos2(text_left, field.top() + 1.0),
        egui::pos2(text_right.max(text_left + 1.0), field.bottom() - 1.0),
    );

    // Reserve the frame under the widgets; its border depends on their state.
    let frame_shape = ui.painter().add(egui::Shape::Noop);
    let hint = RichText::new(if regex_enabled {
        t!("search.regex_placeholder")
    } else {
        t!("search.placeholder")
    })
    .color(colors.secondary);
    let mut search_resp = ui.put(
        text_rect,
        egui::TextEdit::singleline(&mut app.global_search.query)
            .frame(egui::Frame::NONE)
            .margin(egui::Margin::ZERO)
            .hint_text(hint)
            .text_color(colors.text)
            .vertical_align(egui::Align::Center)
            .id_source("global_search_input"),
    );
    let text_menu = crate::ui::components::inline_rename::add_text_context_menu(
        ui,
        &search_resp,
        &mut app.global_search.query,
        false,
    );
    if text_menu.text_changed {
        search_resp.mark_changed();
    }

    let invalid = app.global_search.regex_error == Some(RegexSearchError::InvalidPattern);
    let border = if invalid {
        colors.error
    } else if search_resp.has_focus() {
        colors.accent
    } else if container.hovered() || search_resp.hovered() {
        colors.secondary
    } else {
        colors.card_border
    };
    let border_width = if search_resp.has_focus() || invalid {
        1.5
    } else {
        1.0
    };
    ui.painter().set(
        frame_shape,
        egui::epaint::RectShape::new(
            field,
            CONTROL_RADIUS + 2.0,
            theme::input_bg_color(ui.ctx()),
            Stroke::new(border_width, border),
            StrokeKind::Inside,
        ),
    );
    settings_ui::paint_icon(
        ui.painter(),
        SettingsIcon::Search,
        egui::pos2(field.left() + 10.0 + ICON_SIZE / 2.0, center_y),
        ICON_SIZE,
        colors.secondary,
    );

    let regex_resp = regex_toggle(ui, regex_rect, regex_enabled).on_hover_ui(|ui| {
        ui.strong(if regex_enabled {
            t!("search.regex_on")
        } else {
            t!("search.regex_off")
        });
        ui.label(engine_picker::regex_hint(&app.global_search));
    });
    let regex_changed = regex_resp.clicked();
    if regex_changed {
        app.global_search.search_mode = if regex_enabled {
            SearchMode::Text
        } else {
            SearchMode::Regex
        };
        search_resp.request_focus();
    }

    if has_text && clear_button(ui, clear_rect).clicked() {
        app.global_search.query.clear();
        search_resp.mark_changed();
        search_resp.request_focus();
    }

    if container.clicked() {
        search_resp.request_focus();
        app.global_search.interaction_target = GlobalSearchInteractionTarget::SearchInput;
    }
    keyboard::track_query_focus(&mut app.global_search, &search_resp);
    let search_changed = search_resp.changed() || regex_changed;
    if search_resp.clicked()
        || search_resp.gained_focus()
        || search_changed
        || text_menu.menu_active
    {
        app.global_search.interaction_target = GlobalSearchInteractionTarget::SearchInput;
        app.global_search.rename_state = None;
    }
    if search_changed {
        query_dispatch::query_edited(&mut app.global_search);
        if !app.global_search.query.is_empty()
            && app.context_menu.origin == ContextMenuOrigin::GlobalSearch
        {
            app.context_menu.close();
        }
    }
    saved_searches::save_button(ui, app, save_rect);
    if filters_button(ui, app, filters_rect, panel_fits).clicked() {
        app.global_search.view.filters_panel_visible =
            !app.global_search.view.filters_panel_visible;
        app.save_preferences_async();
    }
    search_resp
}

fn regex_toggle(ui: &mut egui::Ui, rect: Rect, enabled: bool) -> egui::Response {
    let colors = theme::settings_colors(ui.ctx());
    let response = ui
        .interact(
            rect,
            ui.id().with("global_search_regex"),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let active = response.hovered() || response.has_focus();
    if enabled {
        ui.painter().rect(
            rect,
            CONTROL_RADIUS,
            settings_ui::accent_tint(ui.ctx()),
            Stroke::new(1.0, colors.accent),
            StrokeKind::Inside,
        );
    } else if active {
        ui.painter()
            .rect_filled(rect, CONTROL_RADIUS, colors.control_hover);
    }
    let color = if enabled || active {
        colors.accent
    } else {
        colors.secondary
    };
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        ".*",
        egui::FontId::monospace(13.0),
        color,
    );
    if response.has_focus() && !enabled {
        settings_ui::paint_focus_outline(ui, rect, CONTROL_RADIUS);
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            ui.is_enabled(),
            enabled,
            if enabled {
                t!("search.regex_on")
            } else {
                t!("search.regex_off")
            }
            .as_ref(),
        )
    });
    response
}

fn clear_button(ui: &mut egui::Ui, rect: Rect) -> egui::Response {
    let colors = theme::settings_colors(ui.ctx());
    let label = t!("search.clear_query");
    let response = ui
        .interact(
            rect,
            ui.id().with("global_search_clear"),
            egui::Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label.as_ref());
    let active = response.hovered() || response.has_focus();
    if active {
        ui.painter()
            .rect_filled(rect, CONTROL_RADIUS, colors.control_hover);
    }
    settings_ui::paint_icon(
        ui.painter(),
        SettingsIcon::Close,
        rect.center(),
        14.0,
        if active {
            colors.text
        } else {
            colors.secondary
        },
    );
    if response.has_focus() {
        settings_ui::paint_focus_outline(ui, rect, CONTROL_RADIUS);
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label.as_ref())
    });
    response
}

fn filters_label(app: &ImageViewerApp) -> String {
    match app.global_search.active_filters().len() {
        0 => t!("search.filters_button").into_owned(),
        count => t!("search.filters_button_count", count = count).into_owned(),
    }
}

fn filters_button_width(ui: &egui::Ui, app: &ImageViewerApp) -> f32 {
    let text = ui
        .painter()
        .layout_no_wrap(
            filters_label(app),
            egui::FontId::proportional(13.0),
            egui::Color32::WHITE,
        )
        .size()
        .x;
    12.0 + ICON_SIZE + 6.0 + text + 12.0
}

fn filters_button(
    ui: &mut egui::Ui,
    app: &ImageViewerApp,
    rect: Rect,
    panel_fits: bool,
) -> egui::Response {
    let colors = theme::settings_colors(ui.ctx());
    // A window too narrow for the panel keeps the preference but cannot show it.
    let open = app.global_search.view.filters_panel_visible && panel_fits;
    let label = filters_label(app);
    let tooltip = if !panel_fits {
        t!("search.filters_no_room")
    } else if open {
        t!("search.filters_hide")
    } else {
        t!("search.filters_show")
    };
    let sense = if panel_fits {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let response = ui
        .interact(rect, ui.id().with("global_search_filters_button"), sense)
        .on_hover_text(tooltip.as_ref());
    let response = if panel_fits {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    };
    let active = response.hovered() || response.has_focus();
    let (fill, stroke) = if open {
        (settings_ui::accent_tint(ui.ctx()), colors.accent)
    } else if active {
        (colors.control_hover, colors.card_border)
    } else {
        (colors.control, colors.card_border)
    };
    ui.painter().rect(
        rect,
        CONTROL_RADIUS + 2.0,
        fill,
        Stroke::new(1.0, stroke),
        StrokeKind::Inside,
    );
    let tint = if open {
        colors.accent
    } else if panel_fits {
        colors.text
    } else {
        colors.secondary
    };
    settings_ui::paint_icon(
        ui.painter(),
        SettingsIcon::Sliders,
        egui::pos2(rect.left() + 12.0 + ICON_SIZE / 2.0, rect.center().y),
        ICON_SIZE,
        tint,
    );
    ui.painter().text(
        egui::pos2(rect.left() + 12.0 + ICON_SIZE + 6.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        &label,
        egui::FontId::proportional(13.0),
        tint,
    );
    if response.has_focus() {
        settings_ui::paint_focus_outline(ui, rect, CONTROL_RADIUS + 2.0);
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, panel_fits, open, &label)
    });
    response
}
