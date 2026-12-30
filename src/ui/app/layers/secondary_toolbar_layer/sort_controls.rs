use super::{column_options, quick_sort};
use crate::app::ImageViewerApp;
use crate::domain::file_entry::FoldersPosition;
use crate::domain::list_columns::ColumnLayout;
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

pub(super) const FOLDERS_POSITION_MENU_WIDTH: f32 =
    theme::ICON_SIZE_LG + theme::PADDING_SM * 2.0 + 12.0;

/// egui puts a dropdown in its own row, as tall as the minimum control
/// height, and grows that row downward when the text is taller: the dropdown
/// then sits below the bar's centre line. A minimum equal to the dropdown's
/// own height keeps it centred.
pub(super) fn criteria_dropdown(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    layout: &ColumnLayout,
) -> egui::ComboBox {
    let height =
        ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
    ui.spacing_mut().interact_size.y = height.max(ui.spacing().icon_width);
    // egui reuses the last popup height as the next scroll area's limit.
    // A menu first opened with five rows would otherwise clip the sixth.
    let extra = column_options::additional_columns(layout).count();
    egui::ComboBox::from_id_salt((id, extra, height.to_bits()))
        .popup_style(super::menu_popup_style.into())
        .height(super::criteria_menu_height(ui))
}

/// Frameless arrow that reverses an order, for sorting and for grouping.
pub(super) fn direction_button(ui: &mut egui::Ui, symbol: &str, tooltip: &str) -> egui::Response {
    ui.scope(|ui| {
        let hover_color = if ui.visuals().dark_mode {
            theme::color_dark_hover()
        } else {
            theme::color_hover()
        };
        let widgets = &mut ui.visuals_mut().widgets;
        for state in [&mut widgets.inactive, &mut widgets.noninteractive] {
            state.bg_fill = egui::Color32::TRANSPARENT;
            state.weak_bg_fill = egui::Color32::TRANSPARENT;
            state.bg_stroke = egui::Stroke::NONE;
        }
        for state in [&mut widgets.hovered, &mut widgets.active] {
            state.bg_fill = hover_color;
            state.weak_bg_fill = hover_color;
            state.bg_stroke = egui::Stroke::NONE;
        }
        let text = egui::RichText::new(symbol).color(theme::text_color(ui.ctx()));
        ui.add(egui::Button::new(text)).on_hover_text(tooltip)
    })
    .inner
}

pub(super) fn render_sort_controls(
    ui: &mut egui::Ui,
    app: &mut ImageViewerApp,
    quick: Option<quick_sort::Bar>,
) {
    if let Some(bar) = quick {
        let clicked = bar.show(ui, app.current_folder_locked);
        // The regular selector occupies two UI scopes. Keep the IDs after it stable.
        ui.skip_ahead_auto_ids(1);
        if let Some(mode) = clicked.filter(|_| !app.current_folder_locked) {
            app.click_sort_criterion(mode);
        }
    } else {
        render_dropdown(ui, app);
    }
    render_folders_position_menu(ui, app);
}

/// A lock can refer to a column that has since been removed from the global
/// buttons. Show the actual criterion without opening a menu or adding a button.
pub(super) fn locked_label(ui: &mut egui::Ui, label: String, descending: Option<bool>, width: f32) {
    let text = match descending {
        Some(true) => format!("↓ {label}"),
        Some(false) => format!("↑ {label}"),
        None => label,
    };
    ui.scope(|ui| {
        ui.set_max_width(width);
        let text = egui::RichText::new(text).text_style(egui::TextStyle::Button);
        ui.add(egui::Label::new(text).selectable(false).truncate());
    });
}

fn render_dropdown(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    let (current, descending) = app.effective_sort();
    let selected = column_options::sort_label(current, &app.columns.catalog);
    if app.current_folder_locked {
        locked_label(ui, selected, Some(descending), 140.0);
        ui.skip_ahead_auto_ids(1);
        return;
    }
    let sort_symbol = if descending { "↓" } else { "↑" };

    ui.scope(|ui| {
        if direction_button(ui, sort_symbol, &t!("secondary_toolbar.reverse_order")).clicked() {
            app.change_sort_direction(!descending);
        }
    });

    ui.scope(|ui| {
        let hover_color = if ui.visuals().dark_mode {
            theme::color_dark_hover()
        } else {
            theme::color_hover()
        };

        let fg_color = theme::text_color(ui.ctx());
        let combo_bg = theme::input_bg_color(ui.ctx());
        let fg_stroke = egui::Stroke::new(1.0, fg_color);

        ui.visuals_mut().widgets.noninteractive.bg_fill = combo_bg;
        ui.visuals_mut().widgets.noninteractive.fg_stroke = fg_stroke;
        ui.visuals_mut().widgets.noninteractive.bg_stroke = egui::Stroke::NONE;

        ui.visuals_mut().widgets.inactive.bg_fill = combo_bg;
        ui.visuals_mut().widgets.inactive.fg_stroke = fg_stroke;
        ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::NONE;

        ui.visuals_mut().widgets.hovered.bg_fill = hover_color;
        ui.visuals_mut().widgets.hovered.fg_stroke = fg_stroke;
        ui.visuals_mut().widgets.hovered.bg_stroke = egui::Stroke::NONE;

        ui.visuals_mut().widgets.active.bg_fill = hover_color;
        ui.visuals_mut().widgets.active.fg_stroke = fg_stroke;
        ui.visuals_mut().widgets.active.bg_stroke = egui::Stroke::NONE;

        ui.visuals_mut().override_text_color = Some(fg_color);
        let scope = column_options::scope(app);
        let layout = app.columns.preferences.layout(scope);
        criteria_dropdown(ui, ("sort_mode_secondary", scope), layout)
            .selected_text(selected)
            .show_ui(ui, |ui| {
                for (mode, label) in column_options::sort_choices(app) {
                    if ui.selectable_label(current == mode, label).clicked() {
                        app.change_sort_mode(mode);
                    }
                }
            });
    });
}

fn render_folders_position_menu(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    let locked = app.current_folder_locked;
    let current_position = app.folders_position;
    let (symbol, tooltip) = match current_position {
        FoldersPosition::First => ("↑", t!("status_bar.folders_first_hint")),
        FoldersPosition::Last => ("↓", t!("status_bar.folders_last_hint")),
        FoldersPosition::Mixed => ("–", t!("status_bar.folders_mixed_hint")),
    };

    ui.scope(|ui| {
        if locked {
            ui.disable();
        }

        let hover_color = if ui.visuals().dark_mode {
            theme::color_dark_hover()
        } else {
            theme::color_hover()
        };
        let button_size = egui::vec2(
            FOLDERS_POSITION_MENU_WIDTH,
            theme::ICON_SIZE_LG + theme::PADDING_SM * 2.0,
        );
        let (rect, response) = ui.allocate_exact_size(button_size, egui::Sense::click());

        if response.hovered() {
            ui.painter()
                .rect_filled(rect, theme::PADDING_SM, hover_color);
        }

        let icon_color = if locked {
            [150, 150, 150, 180]
        } else if ui.visuals().dark_mode {
            [220, 220, 220, 255]
        } else {
            [60, 60, 60, 255]
        };
        let icon_tint = egui::Color32::from_rgba_premultiplied(
            icon_color[0],
            icon_color[1],
            icon_color[2],
            icon_color[3],
        );
        let folder_center = egui::pos2(
            rect.left() + theme::PADDING_SM + theme::ICON_SIZE_LG * 0.5,
            rect.center().y - 1.0,
        );

        if let Some(texture) = app.svg_icon_manager.get_icon(
            ui.ctx(),
            "folder",
            theme::ICON_SIZE_LG as u32,
            icon_color,
        ) {
            let icon_rect = egui::Rect::from_center_size(
                folder_center,
                egui::vec2(theme::ICON_SIZE_LG, theme::ICON_SIZE_LG),
            );
            ui.painter().image(
                texture.id(),
                icon_rect,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        } else {
            ui.painter().text(
                folder_center,
                egui::Align2::CENTER_CENTER,
                "📁",
                egui::FontId::proportional(theme::ICON_SIZE_LG),
                icon_tint,
            );
        }

        ui.painter().text(
            egui::pos2(rect.right() - theme::PADDING_SM - 5.0, rect.center().y),
            egui::Align2::CENTER_CENTER,
            symbol,
            egui::FontId::proportional(18.0),
            icon_tint,
        );

        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), tooltip.as_ref())
        });
        let popup_id = ui.make_persistent_id("folders_position_menu");
        if !ui.is_enabled() {
            egui::Popup::close_id(ui.ctx(), popup_id);
            return;
        }

        let response = response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tooltip);
        let mut selected = current_position;
        egui::Popup::menu(&response)
            .id(popup_id)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClick)
            .show(|ui| {
                ui.label(t!("status_bar.folders"));
                ui.selectable_value(
                    &mut selected,
                    FoldersPosition::First,
                    t!("status_bar.folders_first"),
                );
                ui.selectable_value(
                    &mut selected,
                    FoldersPosition::Last,
                    t!("status_bar.folders_last"),
                );
                ui.selectable_value(
                    &mut selected,
                    FoldersPosition::Mixed,
                    t!("status_bar.folders_mixed"),
                )
                .on_hover_text(t!("status_bar.folders_mixed_hint"));
            });
        if selected != current_position {
            app.folders_position = selected;
            app.folders_position_normal = selected;
            app.sort_items();
            app.save_preferences();
        }
    });
}
