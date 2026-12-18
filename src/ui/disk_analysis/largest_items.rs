//! "Largest items" tab: top-K heaviest descendants of the current subtree
//! (plan section 4). Rows are plain node indices; all displayed values come
//! from the model at paint time.

use super::{
    analyzer_text_color, attach_row_menu, paint_cell, panel_secondary_text_color, sort_controls,
    style, HEADER_ROW_H, ROW_HEIGHT, TABLE_FONT_SIZE,
};
use crate::app::disk_analysis_model::DiskAnalysisModel;
use crate::app::disk_analysis_query::SizeMetric;
use crate::app::disk_analysis_state::{DiskAnalysisState, LargestColumn};
use crate::infrastructure::windows::formatting::format_size;
use crate::ui::components::settings_ui::{self, paint_icon, SettingsIcon};
use eframe::egui;
use rust_i18n::t;
use std::sync::Arc;

mod layout;

/// Folder/file icon at the start of the Name column.
const NAME_ICON: f32 = 15.0;

pub fn render(state: &mut DiskAnalysisState, ui: &mut egui::Ui) {
    let Some(model) = state.model.clone() else {
        ui.centered_and_justified(|ui| {
            ui.label(t!("disk_analysis.no_model").to_string());
        });
        return;
    };

    sort_controls::render(state, ui);
    if state.largest_rows.is_empty() {
        ui.centered_and_justified(|ui| {
            ui.label(
                egui::RichText::new(if state.largest_is_updating() {
                    t!("disk_analysis.scanning").to_string()
                } else {
                    t!("disk_analysis.largest_empty").to_string()
                })
                .color(panel_secondary_text_color(ui)),
            );
        });
        return;
    }

    let widths = layout::widths(ui, (ui.available_width() - 20.0).max(0.0), &model, state);
    let total_w = widths.iter().sum();

    egui::ScrollArea::horizontal()
        .id_salt("largest_columns_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_min_width(total_w);
            paint_header(ui, total_w, widths, state);
            let rows = state.largest_rows.clone();

            // One-shot scroll request from search activation (plan section 5).
            let scroll_to = state.largest_scroll_to_row.take();
            let mut scroll_area = egui::ScrollArea::vertical()
                .id_salt("disk_analysis_largest_scroll")
                .auto_shrink([false, false]);
            if let Some(row) = scroll_to {
                // Same technique as the text viewer: show_rows positions rows with
                // item spacing, so the stride includes it.
                let row_stride = ROW_HEIGHT + ui.spacing().item_spacing.y;
                scroll_area = scroll_area.vertical_scroll_offset(row as f32 * row_stride);
            }

            scroll_area.show_rows(ui, ROW_HEIGHT, rows.len(), |ui, range| {
                for row in range {
                    let idx = rows[row];
                    let resp =
                        ui.allocate_response(egui::vec2(total_w, ROW_HEIGHT), egui::Sense::click());
                    let selected = state.selected == Some(idx);
                    let bg = row_background(ui, selected, resp.hovered(), row);
                    if bg != egui::Color32::TRANSPARENT {
                        ui.painter().rect_filled(resp.rect, 4.0, bg);
                    }
                    if selected {
                        let bar = egui::Rect::from_min_size(
                            resp.rect.min + egui::vec2(0.0, 5.0),
                            egui::vec2(2.5, resp.rect.height() - 10.0),
                        );
                        ui.painter()
                            .rect_filled(bar, 1.25, style::colors(ui.ctx()).accent);
                    }
                    let truncated = paint_largest_row(
                        ui.painter(),
                        resp.rect,
                        &model,
                        idx,
                        layout::filtered(state, idx),
                        widths,
                        (analyzer_text_color(ui), weak_text(ui)),
                    );
                    if let Some(pos) = resp.hover_pos() {
                        let offset = pos.x - resp.rect.left();
                        if offset < widths[0] && truncated[0] {
                            resp.clone().on_hover_text(&model.nodes[idx as usize].name);
                        } else if offset >= widths[0]
                            && offset < widths[0] + widths[1]
                            && truncated[1]
                        {
                            resp.clone().on_hover_text(model.path_of(idx));
                        }
                    }

                    if resp.clicked() {
                        state.selected = Some(idx);
                    }
                    // Double-clicking a folder drills into it; a file reveals its
                    // parent and highlights the file in the treemap.
                    if resp.double_clicked() {
                        if model.nodes[idx as usize].is_dir {
                            state.navigate_to(idx);
                            state.selected = None;
                        } else {
                            state.reveal_file(idx);
                        }
                    }
                    attach_row_menu(state, ui, &resp, idx, false);
                }
            });
        });
}

pub(crate) fn row_background(
    ui: &egui::Ui,
    selected: bool,
    hovered: bool,
    zebra_index: usize,
) -> egui::Color32 {
    if selected {
        settings_ui::accent_tint(ui.ctx())
    } else if hovered {
        settings_ui::hover_fill(ui.ctx())
    } else if zebra_index % 2 == 1 {
        ui.visuals().faint_bg_color
    } else {
        egui::Color32::TRANSPARENT
    }
}

fn paint_header(ui: &mut egui::Ui, total_w: f32, widths: [f32; 7], state: &mut DiskAnalysisState) {
    let (allocated_rect, _) =
        ui.allocate_exact_size(egui::vec2(total_w, HEADER_ROW_H), egui::Sense::hover());
    // egui reserves item spacing below an allocated row. Treat that reserved
    // space as part of the header bar so the labels are optically centered in
    // the full area above the table instead of only in its upper 24 pixels.
    let header_rect = egui::Rect::from_min_max(
        allocated_rect.min,
        egui::pos2(
            allocated_rect.max.x,
            allocated_rect.max.y + ui.spacing().item_spacing.y,
        ),
    );
    let colors = style::colors(ui.ctx());
    ui.painter()
        .rect_filled(header_rect, egui::CornerRadius::same(4), colors.card);
    ui.painter().hline(
        header_rect.x_range(),
        header_rect.bottom() - 0.5,
        egui::Stroke::new(1.0, colors.separator),
    );
    let columns = [
        (
            Some(LargestColumn::Name),
            t!("disk_analysis.col_name").to_string(),
            false,
        ),
        (
            Some(LargestColumn::Path),
            t!("disk_analysis.col_path").to_string(),
            false,
        ),
        (
            Some(LargestColumn::Type),
            t!("disk_analysis.col_type").to_string(),
            false,
        ),
        (
            Some(LargestColumn::Logical),
            t!("disk_analysis.logical_size_short").to_string(),
            true,
        ),
        (
            Some(LargestColumn::Allocated),
            t!("disk_analysis.allocated_size").to_string(),
            true,
        ),
        (
            Some(LargestColumn::Difference),
            t!("disk_analysis.col_difference").to_string(),
            true,
        ),
        (
            Some(LargestColumn::Files),
            t!("disk_analysis.col_files").to_string(),
            true,
        ),
    ];
    let mut x = header_rect.left();
    for (slot, (column, label, right)) in columns.into_iter().enumerate() {
        let hit = egui::Rect::from_min_size(
            egui::pos2(x, header_rect.top()),
            egui::vec2(widths[slot], header_rect.height()),
        );
        let sort_suffix = column
            .map(|column| sort_controls::header_suffix(state, column))
            .unwrap_or_default();
        paint_header_label(ui, hit, &label, sort_suffix, right, &colors);

        if let Some(column) = column {
            let hint = if column == LargestColumn::Type {
                t!("disk_analysis.largest_group_hint")
            } else {
                t!("disk_analysis.largest_sort_hint")
            };
            let resp = ui
                .allocate_rect(hit, egui::Sense::click())
                .on_hover_text(hint.to_string());
            if resp.clicked() {
                state.update_largest_sort(column);
                state.sync_query_jobs();
            }
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
        x += widths[slot];
    }
}

/// Column title in the secondary colour; the sorted column is in the text
/// colour with its direction arrow in the accent colour.
fn paint_header_label(
    ui: &egui::Ui,
    cell: egui::Rect,
    label: &str,
    arrow: &str,
    right: bool,
    colors: &crate::ui::theme::SettingsColors,
) {
    let font = egui::FontId::proportional(TABLE_FONT_SIZE - 0.5);
    let sorted = !arrow.is_empty();
    let label_color = if sorted {
        colors.text
    } else {
        colors.secondary
    };
    let painter = ui.painter();
    let label = painter.layout_no_wrap(label.to_owned(), font.clone(), label_color);
    let arrow = painter.layout_no_wrap(arrow.to_owned(), font, colors.accent);
    let total = label.size().x + arrow.size().x;
    let left = if right {
        cell.right() - 6.0 - total
    } else {
        cell.left() + 6.0
    };
    let y = cell.center().y - label.size().y / 2.0;
    let label_w = label.size().x;
    painter.galley(egui::pos2(left, y), label, label_color);
    painter.galley(egui::pos2(left + label_w, y), arrow, colors.accent);
}

fn paint_largest_row(
    painter: &egui::Painter,
    rect: egui::Rect,
    model: &Arc<DiskAnalysisModel>,
    idx: u32,
    filtered: Option<(SizeMetric, u64)>,
    widths: [f32; 7],
    colors: (egui::Color32, egui::Color32),
) -> [bool; 2] {
    let (text_color, weak) = colors;
    let node = &model.nodes[idx as usize];
    let values = layout::values(model, idx, filtered);
    let mut x = rect.left();

    let icon = if node.is_dir {
        SettingsIcon::Folder
    } else {
        SettingsIcon::File
    };
    paint_icon(
        painter,
        icon,
        egui::pos2(x + 6.0 + NAME_ICON / 2.0, rect.center().y),
        NAME_ICON,
        weak,
    );
    let mut name_x = x + NAME_ICON + 6.0;
    let name_truncated = paint_cell(
        painter,
        rect,
        &mut name_x,
        widths[0] - NAME_ICON - 6.0,
        &node.name,
        false,
        text_color,
    );
    x += widths[0];
    // Full paths are built only for painted rows (plan section 4).
    let path_truncated = paint_cell(
        painter,
        rect,
        &mut x,
        widths[1],
        &model.path_of(idx),
        false,
        weak,
    );
    let type_text = if node.is_dir {
        t!("disk_analysis.type_folder").to_string()
    } else {
        t!("disk_analysis.type_file").to_string()
    };
    paint_cell(painter, rect, &mut x, widths[2], &type_text, false, weak);
    paint_cell(
        painter, rect, &mut x, widths[3], &values[0], true, text_color,
    );
    paint_cell(
        painter, rect, &mut x, widths[4], &values[1], true, text_color,
    );
    let diff_text = &values[2];
    paint_cell(painter, rect, &mut x, widths[5], diff_text, true, weak);
    let files_text = &values[3];
    paint_cell(painter, rect, &mut x, widths[6], files_text, true, weak);
    [name_truncated, path_truncated]
}

/// Signed logical-minus-allocated difference rendered without any raw u64
/// subtraction (the branch picks the safe order).
pub(crate) fn signed_diff_text(logical: u64, allocated: u64) -> String {
    if logical == allocated {
        "0".to_string()
    } else if logical > allocated {
        format!("+{}", format_size(logical - allocated))
    } else {
        format!("\u{2212}{}", format_size(allocated - logical))
    }
}

/// Weak text color flattened to opaque (painter galley tinting expects it).
pub(crate) fn weak_text(ui: &egui::Ui) -> egui::Color32 {
    let c = panel_secondary_text_color(ui);
    egui::Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 255)
}
