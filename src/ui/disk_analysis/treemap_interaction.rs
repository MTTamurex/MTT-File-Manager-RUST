//! Treemap interaction: hover and selection highlights, drill-down and
//! selection clicks, the hover tooltip and the tile context menu.

use super::{style, treemap, treemap_input};
use crate::app::disk_analysis_model::DiskAnalysisModel;
use crate::app::disk_analysis_query::ActiveWeights;
use crate::app::disk_analysis_state::DiskAnalysisState;
use crate::infrastructure::windows::formatting::format_size;
use eframe::egui;
use rust_i18n::t;
use std::sync::Arc;

/// `rects` holds the container rectangle (pointer area) and the tile area.
#[allow(clippy::too_many_arguments)]
pub(super) fn handle(
    state: &mut DiskAnalysisState,
    ui: &mut egui::Ui,
    model: &Arc<DiskAnalysisModel>,
    placed: &[treemap::PlacedRect],
    (rect, area): (egui::Rect, egui::Rect),
    resp: &egui::Response,
    weights_ref: Option<&ActiveWeights>,
    search_results_rect: Option<egui::Rect>,
) {
    let painter = ui.painter().with_clip_rect(area);
    let weak_color = style::colors(ui.ctx()).secondary;

    // Geometric hover check instead of `resp.hover_pos()`: when the clamped
    // tooltip covers the pointer (near window edges) its layer steals the
    // hover from this response, hiding the tooltip next frame and making it
    // flicker. Keep that workaround only for our own tooltip, not for windows
    // or popups covering the treemap.
    let pointer = ui
        .input(|i| i.pointer.hover_pos())
        .filter(|p| rect.contains(*p))
        .filter(|p| treemap_input::allows_pointer(ui, *p))
        .filter(|p| !search_results_rect.is_some_and(|popup| popup.contains(*p)));
    let hovered = pointer
        .and_then(|pos| treemap::hit_test(placed, pos))
        .map(|p| p.idx);
    state.hovered = hovered;
    if hovered.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if let Some(h) = hovered {
        if let Some(p) = placed.iter().find(|p| p.idx == h) {
            let lift = if ui.visuals().dark_mode {
                egui::Color32::from_white_alpha(18)
            } else {
                egui::Color32::from_black_alpha(14)
            };
            painter.rect_filled(p.rect.shrink(0.5), 0.0, lift);
            painter.rect_stroke(
                p.rect.shrink(0.5),
                0.0,
                egui::Stroke::new(1.5, ui.visuals().strong_text_color()),
                egui::StrokeKind::Inside,
            );
        }
    }
    // Persistent selection highlight: black + yellow remain visible over every
    // category color, while the center marker locates even very small tiles.
    if let Some(sel) = state.selected {
        if let Some(p) = placed.iter().find(|p| p.idx == sel) {
            let selected_fill = egui::Color32::from_rgba_unmultiplied(255, 230, 0, 45);
            let selected_yellow = egui::Color32::from_rgb(255, 230, 0);
            painter.rect_filled(p.rect.shrink(0.5), 0.0, selected_fill);
            painter.rect_stroke(
                p.rect.shrink(0.5),
                0.0,
                egui::Stroke::new(5.0, egui::Color32::BLACK),
                egui::StrokeKind::Inside,
            );
            if p.rect.width() > 3.0 && p.rect.height() > 3.0 {
                painter.rect_stroke(
                    p.rect.shrink(1.5),
                    0.0,
                    egui::Stroke::new(2.0, selected_yellow),
                    egui::StrokeKind::Inside,
                );
            }
            let marker_radius = (p.rect.width().min(p.rect.height()) * 0.2).clamp(3.0, 6.0);
            painter.circle_filled(p.rect.center(), marker_radius, egui::Color32::BLACK);
            painter.circle_filled(p.rect.center(), marker_radius * 0.5, selected_yellow);
        }
    }
    let click_pos = resp
        .interact_pointer_pos()
        .filter(|p| treemap_input::allows_pointer(ui, *p));
    let primary_clicked = resp.clicked() && click_pos.is_some();
    let secondary_clicked = resp.secondary_clicked() && click_pos.is_some();
    if primary_clicked {
        state.context_menu = None;
        if let Some(pos) = click_pos {
            if let Some(p) = treemap::hit_test(placed, pos) {
                // Reparse points are leaves: never drill into them.
                if p.is_dir && !model.nodes[p.idx as usize].is_reparse {
                    // Full ancestor chain so the breadcrumb shows the whole
                    // path even when clicking a nested frame directly.
                    state.drill_stack = model.chain_to(p.idx);
                    state.hovered = None;
                    state.selected = None;
                } else if !p.is_dir {
                    state.selected = Some(p.idx);
                }
            }
        }
    }

    // Right-click a tile: remember the target for the context menu below.
    if secondary_clicked {
        // The restricted-items node has no path: nothing to open.
        state.context_menu = click_pos
            .and_then(|pos| treemap::hit_test(placed, pos))
            .map(|p| p.idx)
            .filter(|&idx| !model.is_synthetic(idx));
    }

    // Tooltip for the hovered node (hidden while the context menu is open).
    if state.context_menu.is_none() {
        if let (Some(h), Some(pos)) = (hovered, pointer) {
            let node = &model.nodes[h as usize];
            let logical = if node.is_dir {
                node.subtree_size
            } else {
                node.size
            };
            let allocated = if node.is_dir {
                node.subtree_allocated_size
            } else {
                node.allocated_size
            };
            // Percentages follow the active weight basis so they always match
            // the rendered areas.
            let value = treemap::tile_value(model, h, state.metric, weights_ref);
            let parent_value =
                treemap::tile_value(model, node.parent, state.metric, weights_ref).max(1);
            let percent = (value as f64 / parent_value as f64) * 100.0;
            // Clamp so the tooltip stays inside the window and gets a usable width.
            let screen = ui.ctx().viewport_rect();
            let tooltip_pos = egui::pos2(
                (pos.x + 14.0)
                    .min(screen.max.x - 500.0)
                    .max(screen.min.x + 4.0),
                (pos.y + 12.0).min(screen.max.y - 120.0),
            );
            egui::Area::new(treemap_input::tooltip_id())
                .order(egui::Order::Tooltip)
                .interactable(false)
                .fixed_pos(tooltip_pos)
                .show(ui.ctx(), |ui| {
                    // Non-interactive tooltip: clicks pass through to the treemap.
                    ui.style_mut().interaction.selectable_labels = false;
                    crate::ui::theme::effects::popup_frame(ui).show(ui, |ui| {
                        ui.set_max_width(480.0);
                        ui.add(
                            egui::Label::new(egui::RichText::new(&node.name).strong())
                                .wrap_mode(egui::TextWrapMode::Wrap),
                        );
                        ui.label(format!(
                            "{}: {} · {}: {} · {:.1}%",
                            t!("disk_analysis.logical_size"),
                            format_size(logical),
                            t!("disk_analysis.allocated_size"),
                            format_size(allocated),
                            percent
                        ));
                        if node.is_restricted {
                            ui.label(
                                egui::RichText::new(
                                    t!("disk_analysis.restricted_hint").to_string(),
                                )
                                .color(weak_color),
                            );
                        } else if node.is_dir {
                            ui.label(
                                egui::RichText::new(t!("disk_analysis.drill_hint").to_string())
                                    .color(weak_color),
                            );
                        }
                    });
                });
        }
    }

    // Context menu for the right-clicked tile (open folder in the main app).
    // Opens at the pointer position; only when a tile was actually hit.
    let context_menu_id = egui::Id::new("disk_analysis_tile_context");
    let open_cmd = if secondary_clicked && state.context_menu.is_some() {
        Some(egui::SetOpenCommand::Bool(true))
    } else if primary_clicked {
        Some(egui::SetOpenCommand::Bool(false))
    } else {
        None
    };
    let menu = egui::Popup::context_menu(resp)
        .id(context_menu_id)
        .open_memory(open_cmd);
    if let Some(menu_resp) = menu.show(|ui| {
        ui.button(t!("disk_analysis.open_in_main_app").to_string())
            .clicked()
    }) {
        if menu_resp.inner {
            if let Some(menu_idx) = state.context_menu {
                let target = model.path_of(menu_idx);
                let is_dir = model.nodes[menu_idx as usize].is_dir;
                crate::disk_analyzer::open_in_main::open_path_in_main_app(&target, is_dir);
            }
            egui::Popup::close_id(ui.ctx(), context_menu_id);
        }
    }
    // Keep state in sync when egui closes the popup (outside click, etc.)
    // so the tooltip suppression below is lifted.
    if state.context_menu.is_some() && !egui::Popup::is_id_open(ui.ctx(), context_menu_id) {
        state.context_menu = None;
    }
}
