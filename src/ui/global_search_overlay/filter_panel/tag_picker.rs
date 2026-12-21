//! Tag filter: a drop-down with the global modes (all items, any tag) and a
//! checklist of tags. Selecting several tags matches any of them.

use super::super::layout::{CONTROL_HEIGHT, CONTROL_RADIUS};
use crate::app::global_search_state::GlobalSearchTagFilter;
use crate::app::state::ImageViewerApp;
use crate::ui::theme;
use eframe::egui;
use rust_i18n::t;

/// Fixed width of the tag filter popup (pixels).
const TAG_FILTER_POPUP_WIDTH: f32 = 220.0;

fn popup_id() -> egui::Id {
    egui::Id::new("global_search_tag_filter_popup")
}

/// The popup is only drawn with the panel; a hidden panel must not bring it
/// back open.
pub(super) fn close(ctx: &egui::Context) {
    ctx.memory_mut(|memory| memory.data.remove::<bool>(popup_id()));
}

/// Renders the tag filter button and its popup.
///
/// The popup is a three-zone container:
/// 1. global modes (`All` / `Any tag`) — radio-style selection
/// 2. per-tag checkboxes for specific selections
/// 3. "Clear all" button when the filter is active
///
/// Visual feedback (the checkmark next to each selected option) is drawn
/// manually with `painter.text` because the global `visuals_mut()`
/// overrides applied to the modal suppress `selectable_label`'s built-in
/// checkmark, leaving selected options indistinguishable from the rest.
pub(super) fn render(ui: &mut egui::Ui, app: &mut ImageViewerApp) {
    let button_label: String = match &app.global_search.tag_filter {
        GlobalSearchTagFilter::All => t!("search.filter_tag_all").to_string(),
        GlobalSearchTagFilter::Any => t!("search.filter_tag_any").to_string(),
        GlobalSearchTagFilter::Selected(ids) if ids.len() == 1 => app
            .tag_definitions
            .get(&ids[0])
            .map(|tag| tag.name.clone())
            .unwrap_or_else(|| t!("search.filter_tag_any").to_string()),
        GlobalSearchTagFilter::Selected(ids) => {
            format!("{} {}", ids.len(), t!("search.filter_tag_selected_suffix"),)
        }
    };

    let popup_id = popup_id();
    let mut show_popup = ui
        .ctx()
        .memory(|m| m.data.get_temp::<bool>(popup_id).unwrap_or(false));

    let button_response = trigger(ui, &button_label, show_popup);
    let button_rect = button_response.rect;

    if button_response.clicked() {
        show_popup = !show_popup;
        ui.ctx()
            .memory_mut(|m| m.data.insert_temp::<bool>(popup_id, show_popup));
    }

    if !show_popup {
        return;
    }

    let mut close_popup = false;
    let mut item_clicked = false;
    let popup_pos = egui::pos2(button_rect.left(), button_rect.bottom() + 2.0);
    let button_width = button_rect.width();

    // Clone the ordered tag-ID snapshot once (O(1) Arc clone) and reuse it for
    // both the width measurement pass and the render pass below.
    let sorted_ids = app.sorted_tag_ids();

    // Pre-compute the optimal popup width by measuring the widest label.
    // Each row has: 6px left pad + 14px leading column + 6px gap + text + 8px right pad.
    let font_id = egui::FontId::proportional(12.0);
    let leading_col = 6.0 + 14.0 + 6.0 + 8.0; // 34px fixed overhead per row
    let opt_popup_width = ui.fonts_mut(|fonts| {
        let mut max_w = TAG_FILTER_POPUP_WIDTH;
        let all_w = fonts
            .layout_no_wrap(
                t!("search.filter_tag_all").to_string(),
                font_id.clone(),
                egui::Color32::WHITE,
            )
            .rect
            .width();
        max_w = max_w.max(all_w + leading_col);
        let any_w = fonts
            .layout_no_wrap(
                t!("search.filter_tag_any").to_string(),
                font_id.clone(),
                egui::Color32::WHITE,
            )
            .rect
            .width();
        max_w = max_w.max(any_w + leading_col);
        for &tag_id in sorted_ids.iter() {
            if let Some(tag) = app.tag_definitions.get(&tag_id) {
                let tw = fonts
                    .layout_no_wrap(tag.name.clone(), font_id.clone(), egui::Color32::WHITE)
                    .rect
                    .width();
                max_w = max_w.max(tw + leading_col);
            }
        }
        if !matches!(app.global_search.tag_filter, GlobalSearchTagFilter::All) {
            let cw = fonts
                .layout_no_wrap(
                    t!("search.filter_tag_clear").to_string(),
                    font_id.clone(),
                    egui::Color32::WHITE,
                )
                .rect
                .width();
            max_w = max_w.max(cw + 16.0); // button padding
        }
        max_w.max(button_width - 8.0)
    });

    let popup_response = egui::Area::new(popup_id)
        .order(egui::Order::Foreground)
        .fixed_pos(popup_pos)
        .show(ui.ctx(), |ui| {
            // Override visuals for the popup body so selectable_label's
            // background matches the popup frame.
            let dark_mode = ui.visuals().dark_mode;
            let popup_fill = theme::palette::panel(
                ui.ctx(),
                if dark_mode {
                    egui::Color32::from_rgb(40, 40, 44)
                } else {
                    egui::Color32::from_rgb(245, 245, 247)
                },
            );
            ui.visuals_mut().widgets.inactive.bg_fill = popup_fill;
            ui.visuals_mut().widgets.hovered.bg_fill = theme::palette::hover(
                ui.ctx(),
                if dark_mode {
                    egui::Color32::from_rgb(58, 58, 62)
                } else {
                    egui::Color32::from_rgb(225, 225, 230)
                },
            );
            ui.visuals_mut().widgets.hovered.weak_bg_fill = ui.visuals().widgets.hovered.bg_fill;
            ui.visuals_mut().widgets.active.bg_fill = ui.visuals().widgets.hovered.bg_fill;
            ui.visuals_mut().widgets.active.weak_bg_fill = ui.visuals().widgets.hovered.bg_fill;
            ui.visuals_mut().selection.bg_fill = theme::selection_color(ui.ctx());
            ui.visuals_mut().selection.stroke =
                egui::Stroke::new(1.0, theme::selection_text_color(ui.ctx()));

            theme::effects::popup_frame(ui)
                .inner_margin(egui::Margin::same(4))
                .show(ui, |ui| {
                    ui.set_min_width(opt_popup_width);
                    ui.set_max_width(opt_popup_width);
                    ui.spacing_mut().item_spacing.y = 2.0;

                    // --- Zone 1: global modes (radio) ---
                    let is_all = matches!(app.global_search.tag_filter, GlobalSearchTagFilter::All);
                    if popup_menu_item(ui, is_all, t!("search.filter_tag_all").as_ref(), None)
                        .clicked()
                    {
                        app.global_search.tag_filter = GlobalSearchTagFilter::All;
                        close_popup = true;
                        item_clicked = true;
                    }
                    let is_any = matches!(app.global_search.tag_filter, GlobalSearchTagFilter::Any);
                    if popup_menu_item(ui, is_any, t!("search.filter_tag_any").as_ref(), None)
                        .clicked()
                    {
                        app.global_search.tag_filter = GlobalSearchTagFilter::Any;
                        close_popup = true;
                        item_clicked = true;
                    }

                    ui.separator();

                    // --- Zone 2: per-tag checkboxes ---
                    if app.tag_definitions.is_empty() {
                        ui.add_space(2.0);
                        ui.weak(t!("search.filter_tag_no_tags"));
                    } else {
                        // Snapshot selected IDs to avoid borrow issues
                        // while iterating tag definitions.
                        let selected_ids: Vec<i64> = match &app.global_search.tag_filter {
                            GlobalSearchTagFilter::Selected(ids) => ids.clone(),
                            _ => Vec::new(),
                        };

                        for &tag_id in sorted_ids.iter() {
                            let Some(tag) = app.tag_definitions.get(&tag_id) else {
                                continue;
                            };
                            let is_selected = selected_ids.contains(&tag_id);
                            let dot_color = Some(tag.color.to_color32());
                            if popup_menu_item(ui, is_selected, &tag.name, dot_color).clicked() {
                                toggle_tag_in_filter(&mut app.global_search.tag_filter, tag_id);
                                item_clicked = true;
                            }
                        }
                    }

                    // --- Zone 3: explicit clear button ---
                    let has_active_filter =
                        !matches!(app.global_search.tag_filter, GlobalSearchTagFilter::All);
                    if has_active_filter {
                        ui.separator();
                        if ui.button(t!("search.filter_tag_clear")).clicked() {
                            app.global_search.tag_filter = GlobalSearchTagFilter::All;
                            close_popup = true;
                            item_clicked = true;
                        }
                    }
                });
        });

    if close_popup {
        ui.ctx()
            .memory_mut(|m| m.data.insert_temp::<bool>(popup_id, false));
    } else if !item_clicked && ui.ctx().input(|i| i.pointer.any_pressed()) {
        // Only run the outside-click check when no popup item consumed the
        // click. This prevents the fragile rect-based check from closing
        // the popup on the same frame a tag is clicked.
        if let Some(pointer_pos) = ui.ctx().input(|i| i.pointer.press_origin()) {
            let clicked_button = button_rect.contains(pointer_pos);
            let clicked_popup = popup_response.response.rect.contains(pointer_pos);
            if !clicked_button && !clicked_popup {
                ui.ctx()
                    .memory_mut(|m| m.data.insert_temp::<bool>(popup_id, false));
            }
        }
    }
}

/// A full-width field that looks like the panel's other drop-downs.
fn trigger(ui: &mut egui::Ui, label: &str, open: bool) -> egui::Response {
    let colors = theme::settings_colors(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), CONTROL_HEIGHT),
        egui::Sense::click(),
    );
    let visuals = if open || response.hovered() {
        &ui.visuals().widgets.hovered
    } else {
        &ui.visuals().widgets.inactive
    };
    ui.painter().rect(
        rect,
        CONTROL_RADIUS,
        visuals.weak_bg_fill,
        visuals.bg_stroke,
        egui::StrokeKind::Inside,
    );
    let arrow = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 12.0, rect.center().y),
        egui::vec2(8.0, 5.0),
    );
    ui.painter().add(egui::Shape::convex_polygon(
        vec![arrow.left_top(), arrow.right_top(), arrow.center_bottom()],
        colors.secondary,
        egui::Stroke::NONE,
    ));
    let text_width = (arrow.left() - rect.left() - 14.0).max(1.0);
    let text = crate::ui::views::list_view::truncate_text_for_column(
        label,
        text_width,
        &egui::FontId::proportional(13.0),
        ui,
    );
    ui.painter().text(
        egui::pos2(rect.left() + 8.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(13.0),
        colors.text,
    );
    if response.has_focus() {
        crate::ui::components::settings_ui::paint_focus_outline(ui, rect, CONTROL_RADIUS);
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, ui.is_enabled(), label)
    });
    response
}

/// Renders a single popup menu row with a manual checkmark (✓) prefix when
/// `selected` is `true`, plus an optional colored tag icon (used for
/// per-tag rows). The whole row is clickable; hover and selection states
/// are painted manually for full control.
fn popup_menu_item(
    ui: &mut egui::Ui,
    selected: bool,
    label: &str,
    leading_color: Option<egui::Color32>,
) -> egui::Response {
    let row_height = 22.0;
    let desired_width = ui.available_width();
    let (row_rect, response) =
        ui.allocate_exact_size(egui::vec2(desired_width, row_height), egui::Sense::click());

    // Background: highlight on hover or when selected.
    if selected {
        let fill = ui.visuals().selection.bg_fill;
        ui.painter().rect_filled(row_rect, 4.0, fill);
    } else if response.hovered() {
        let fill = ui.visuals().widgets.hovered.bg_fill;
        ui.painter().rect_filled(row_rect, 4.0, fill);
    }

    // Leading column: optional colored tag icon OR checkmark for selected rows.
    let leading_size = 14.0_f32;
    let leading_rect = egui::Rect::from_min_size(
        egui::pos2(
            row_rect.left() + 6.0,
            row_rect.center().y - leading_size * 0.5,
        ),
        egui::vec2(leading_size, leading_size),
    );
    if let Some(color) = leading_color {
        crate::ui::tag_icon::paint_filled(ui.painter(), leading_rect.center(), 10.0, color);
    } else if selected {
        // Draw a checkmark using the selection's text color for contrast.
        let text_color = if ui.visuals().dark_mode {
            egui::Color32::WHITE
        } else {
            egui::Color32::BLACK
        };
        ui.painter().text(
            leading_rect.center(),
            egui::Align2::CENTER_CENTER,
            "✓",
            egui::FontId::proportional(12.0),
            text_color,
        );
    }

    // Label.
    let text_x = row_rect.left() + 6.0 + leading_size + 6.0;
    let text_color = if selected {
        theme::selection_text_color(ui.ctx())
    } else {
        ui.visuals().text_color()
    };
    ui.painter().text(
        egui::pos2(text_x, row_rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(12.0),
        text_color,
    );

    response
}

/// Toggles `tag_id` membership in the given filter, transitioning between
/// the three global states (`All` / `Any` / `Selected`) according to the
/// state-machine rules:
/// - From `All` or `Any` + click any tag  → `Selected([tag_id])`
/// - From `Selected(ids)` + click new tag  → `Selected(ids + [tag_id])`
/// - From `Selected(ids)` + click existing  → removes the tag; if `ids`
///   becomes empty, transitions back to `All`.
fn toggle_tag_in_filter(filter: &mut GlobalSearchTagFilter, tag_id: i64) {
    match filter {
        GlobalSearchTagFilter::All | GlobalSearchTagFilter::Any => {
            *filter = GlobalSearchTagFilter::Selected(vec![tag_id]);
        }
        GlobalSearchTagFilter::Selected(ids) => {
            if let Some(pos) = ids.iter().position(|id| *id == tag_id) {
                ids.remove(pos);
                if ids.is_empty() {
                    *filter = GlobalSearchTagFilter::All;
                }
            } else {
                ids.push(tag_id);
            }
        }
    }
}
