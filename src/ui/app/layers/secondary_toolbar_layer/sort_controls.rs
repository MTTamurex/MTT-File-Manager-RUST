use crate::app::ImageViewerApp;
use crate::domain::file_entry::{FoldersPosition, SortMode};
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

pub(super) const FOLDERS_POSITION_MENU_WIDTH: f32 =
    theme::ICON_SIZE_LG + theme::PADDING_SM * 2.0 + 12.0;

/// egui puts a dropdown in its own row, as tall as the minimum control
/// height, and grows that row downward when the text is taller: the dropdown
/// then sits below the bar's centre line. A minimum equal to the dropdown's
/// own height keeps it centred.
pub(super) fn center_dropdown(ui: &mut egui::Ui) {
    let height =
        ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y;
    ui.spacing_mut().interact_size.y = height.max(ui.spacing().icon_width);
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

pub(super) fn render_sort_controls(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    let locked = app.current_folder_locked;
    let sort_symbol = if app.sort_descending {
        "\u{2193}"
    } else {
        "\u{2191}"
    };

    ui.scope(|ui| {
        if locked {
            ui.disable();
        }
        if direction_button(ui, sort_symbol, &t!("secondary_toolbar.reverse_order")).clicked() {
            app.change_sort_direction(!app.sort_descending);
        }
    });

    ui.scope(|ui| {
        if locked {
            ui.disable();
        }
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
        center_dropdown(ui);

        egui::ComboBox::from_id_salt("sort_mode_secondary")
            .popup_style(super::menu_popup_style.into())
            .selected_text(match app.sort_mode {
                SortMode::Name => t!("secondary_toolbar.sort_name"),
                SortMode::Date => t!("secondary_toolbar.sort_date"),
                SortMode::Size => t!("secondary_toolbar.sort_size"),
                SortMode::Type => t!("secondary_toolbar.sort_type"),
                SortMode::DriveTotalSpace => t!("secondary_toolbar.sort_total_space"),
                SortMode::DriveFreeSpace => t!("secondary_toolbar.sort_free_space"),
                SortMode::DriveLetter => t!("secondary_toolbar.sort_drive_letter"),
                SortMode::Column(crate::domain::list_columns::ColumnId::Tags) => {
                    t!("column_headers.app_tags")
                }
                SortMode::Column(crate::domain::list_columns::ColumnId::OriginalLocation) => {
                    t!("column_headers.original_location")
                }
                SortMode::Column(crate::domain::list_columns::ColumnId::Location) => {
                    t!("column_headers.location")
                }
                SortMode::Column(id) => app
                    .columns
                    .catalog
                    .iter()
                    .find(|column| column.id == id)
                    .map(|column| column.label.clone().into())
                    .unwrap_or_else(|| t!("column_headers.custom_sort")),
            })
            .show_ui(ui, |ui| {
                if ui
                    .selectable_value(
                        &mut SortMode::Name,
                        app.sort_mode,
                        t!("secondary_toolbar.sort_name"),
                    )
                    .clicked()
                {
                    app.change_sort_mode(SortMode::Name);
                }

                if app.navigation_state.is_computer_view {
                    if ui
                        .selectable_value(
                            &mut SortMode::DriveTotalSpace,
                            app.sort_mode,
                            t!("secondary_toolbar.sort_total_space"),
                        )
                        .clicked()
                    {
                        app.change_sort_mode(SortMode::DriveTotalSpace);
                    }
                    if ui
                        .selectable_value(
                            &mut SortMode::DriveFreeSpace,
                            app.sort_mode,
                            t!("secondary_toolbar.sort_free_space"),
                        )
                        .clicked()
                    {
                        app.change_sort_mode(SortMode::DriveFreeSpace);
                    }
                    if ui
                        .selectable_value(
                            &mut SortMode::DriveLetter,
                            app.sort_mode,
                            t!("secondary_toolbar.sort_drive_letter"),
                        )
                        .clicked()
                    {
                        app.change_sort_mode(SortMode::DriveLetter);
                    }
                } else {
                    if ui
                        .selectable_value(
                            &mut SortMode::Date,
                            app.sort_mode,
                            t!("secondary_toolbar.sort_date"),
                        )
                        .clicked()
                    {
                        app.change_sort_mode(SortMode::Date);
                    }
                    if ui
                        .selectable_value(
                            &mut SortMode::Size,
                            app.sort_mode,
                            t!("secondary_toolbar.sort_size"),
                        )
                        .clicked()
                    {
                        app.change_sort_mode(SortMode::Size);
                    }
                    if ui
                        .selectable_value(
                            &mut SortMode::Type,
                            app.sort_mode,
                            t!("secondary_toolbar.sort_type"),
                        )
                        .clicked()
                    {
                        app.change_sort_mode(SortMode::Type);
                    }
                }
                for (id, label) in super::column_options::for_app(app) {
                    let mode = SortMode::Column(id);
                    if ui.selectable_label(app.sort_mode == mode, label).clicked() {
                        app.change_sort_mode(mode);
                    }
                }
            });
    });

    render_folders_position_menu(ui, app);
    super::group_controls::render(ui, app);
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
