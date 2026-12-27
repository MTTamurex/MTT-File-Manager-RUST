//! Manual virtualization, scroll handling and visible row tracking.

mod rows;

use eframe::egui::{self, Rect, Sense, Ui};

use super::item_renderer::render_list_item;
use super::scroll;
use super::{ColumnWidths, ListViewContext, ListViewOperations};
use crate::application::grouping::GroupKey;
use crate::ui::views::group_header::{render_group_header, GROUP_GAP, GROUP_HEADER_HEIGHT};
use crate::ui::views::rectangle_selection::{
    GroupedProjectionIdentity, GroupedRectangleLayout, GroupedRectangleMetrics,
    GroupedRectangleSection, ListRectangleMetrics, RectangleSelectionMetrics,
    RectangleSelectionView,
};

/// Result of user interactions during rendering
pub(super) struct InteractionResult {
    pub clicked_item: Option<usize>,
    pub double_clicked_item: Option<usize>,
    pub secondary_clicked_item: Option<usize>,
    pub empty_area_click: bool,
    pub empty_area_secondary_click: bool,
    pub toggled_group: Option<GroupKey>,
}

/// Renders the virtualized list content and records the visible items.
pub(super) fn render_virtualized_content(
    ui: &mut Ui,
    ctx: &mut ListViewContext,
    ops: &mut dyn ListViewOperations,
    available_w: f32,
    row_height: f32,
    mut col_widths: ColumnWidths,
) -> InteractionResult {
    let total_rows = ctx.items.len();
    let grouped = ctx.group_projection.is_grouped();
    ctx.visible_group_paths.clear();
    let mut clicked_item = None;
    let mut double_clicked_item = None;
    let mut secondary_clicked_item = None;
    let mut secondary_clicked_empty_area = false;

    // --- MANUAL VIRTUALIZATION START ---
    let total_content_height = if grouped {
        grouped_content_height(ctx, row_height)
    } else {
        total_rows as f32 * row_height
    };
    let scroll_x = *ctx.mut_scroll_offset_x;
    let (viewport_rect, content_width) = super::horizontal::row_layout(
        ui.available_rect_before_wrap(),
        available_w,
        ui.clip_rect(),
        scroll_x,
        &mut col_widths,
    );
    let max_scroll_x = (content_width - viewport_rect.width()).max(0.0);
    let viewport_h = viewport_rect.height();
    let max_scroll = (total_content_height - viewport_h).max(0.0);

    // 1. Handle mouse wheel scroll (Manual Source of Truth)
    let pointer_over_viewport = ui.ctx().pointer_hover_pos().is_some_and(|pos| {
        viewport_rect.contains(pos)
            && ui
                .ctx()
                .layer_id_at(pos)
                .is_none_or(|layer| layer.order == egui::Order::Background)
    });
    let consume_scroll = pointer_over_viewport && !ctx.global_search_active;
    scroll::apply_scroll_input(
        ui,
        ctx.mut_scroll_offset_y,
        max_scroll,
        consume_scroll,
        ctx.scroll_interpolation_enabled,
    );

    // 2. Clamp scroll offset
    *ctx.mut_scroll_offset_y = ctx.mut_scroll_offset_y.clamp(0.0, max_scroll);

    // 2.5 KEYBOARD SCROLL SYNC: Ensure selected item is visible
    if ctx.scroll_to_selected {
        if let Some(selected_idx) = ctx.selected_item {
            if selected_idx < total_rows {
                let item_top = if grouped {
                    grouped_item_top(ctx, selected_idx, row_height)
                } else {
                    Some(selected_idx as f32 * row_height)
                };
                if let Some(item_top) = item_top {
                    let item_bottom = item_top + row_height;

                    let current_scroll_check = *ctx.mut_scroll_offset_y;

                    // Scroll up if item is above viewport
                    if item_top < current_scroll_check {
                        *ctx.mut_scroll_offset_y = item_top.max(0.0);
                    }
                    // Scroll down if item is below viewport
                    else if item_bottom > current_scroll_check + viewport_h {
                        *ctx.mut_scroll_offset_y =
                            (item_bottom - viewport_h).clamp(0.0, max_scroll);
                    }
                }
            }
        }
    }

    let target_scroll = *ctx.mut_scroll_offset_y;
    let (current_scroll, scroll_delta) = scroll::compute_visual_scroll(
        ui,
        target_scroll,
        viewport_h,
        max_scroll,
        ctx.generation,
        ctx.scroll_interpolation_enabled,
    );
    let is_scrolling = crate::ui::views::common::track_thumbnail_scroll(
        target_scroll,
        scroll_delta,
        ctx.last_scroll_offset,
        ctx.last_scroll_time,
    );

    let bg_response = ui.interact(
        viewport_rect,
        ui.id().with("list_bg"),
        Sense::click_and_drag(),
    );

    let rectangle_geometry_needed = ctx.rectangle_selection_state.is_some()
        || bg_response.drag_started_by(egui::PointerButton::Primary);
    let rectangle_metrics = if ctx.is_computer_view {
        None
    } else if grouped && rectangle_geometry_needed {
        Some(RectangleSelectionMetrics::Grouped(
            grouped_list_rectangle_metrics(ctx, row_height, content_width, total_content_height),
        ))
    } else if !grouped {
        Some(RectangleSelectionMetrics::List(ListRectangleMetrics {
            count: total_rows,
            row_height,
            content_width,
            content_height: total_content_height,
        }))
    } else {
        None
    };
    ctx.rectangle_selection_frame.begin(
        viewport_rect,
        scroll_x,
        current_scroll,
        max_scroll_x,
        max_scroll,
        rectangle_metrics,
    );

    // 3. Render Virtual List
    if !ctx.is_computer_view
        && ctx.rectangle_selection_state.is_none()
        && bg_response.drag_started_by(egui::PointerButton::Primary)
    {
        if let Some(origin) = ui.input(|input| input.pointer.press_origin()) {
            ctx.rectangle_selection_frame.request_start(origin);
        }
    }

    let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(viewport_rect));
    // CLIP FIX: Intersect with parent clip rect to ensure content never
    // extends beyond the central panel bounds into the right sidebar.
    child_ui.set_clip_rect(viewport_rect.intersect(ui.clip_rect()));
    if total_rows == 0 && !ctx.compact {
        child_ui.painter().text(
            viewport_rect.center(),
            egui::Align2::CENTER_CENTER,
            rust_i18n::t!("panels.empty_folder"),
            egui::FontId::proportional(14.0),
            crate::ui::theme::text_color(ui.ctx()),
        );
    }

    let content_min = viewport_rect.min - egui::vec2(scroll_x, 0.0);

    let mut toggled_group = None;
    if grouped {
        render_grouped_virtualized(
            &mut child_ui,
            ctx,
            ops,
            content_min,
            current_scroll,
            content_width,
            row_height,
            &col_widths,
            viewport_h,
            &mut clicked_item,
            &mut double_clicked_item,
            &mut secondary_clicked_item,
            &mut secondary_clicked_empty_area,
            &mut toggled_group,
        );
    } else {
        render_regular_virtualized(
            &mut child_ui,
            ctx,
            ops,
            content_min,
            current_scroll,
            total_rows,
            content_width,
            row_height,
            &col_widths,
            is_scrolling,
            &mut clicked_item,
            &mut double_clicked_item,
            &mut secondary_clicked_item,
            &mut secondary_clicked_empty_area,
        );
    }
    if grouped
        && ctx.rectangle_selection_frame.metrics.is_none()
        && ctx.rectangle_selection_frame.start_screen_pos.is_some()
    {
        ctx.rectangle_selection_frame.metrics = Some(RectangleSelectionMetrics::Grouped(
            grouped_list_rectangle_metrics(ctx, row_height, content_width, total_content_height),
        ));
    }

    if let Some(state) = ctx.rectangle_selection_state.filter(|state| {
        matches!(state.view, RectangleSelectionView::List) && state.generation == ctx.generation
    }) {
        crate::ui::views::rectangle_selection::paint_overlay(
            ui,
            state,
            viewport_rect,
            scroll_x,
            current_scroll,
        );
    }

    // 4. Custom Scrollbar with Track-Click
    if total_content_height > viewport_h {
        crate::ui::floating_scrollbar::show(
            ui,
            ui.id().with("list_scrollbar"),
            viewport_rect,
            total_content_height,
            max_scroll,
            current_scroll,
            ctx.mut_scroll_offset_y,
        );
    }
    // --- MANUAL VIRTUALIZATION END ---

    // Fallback global: detect secondary click on empty area if no item was clicked
    let empty_area_secondary_click = secondary_clicked_item.is_none()
        && (secondary_clicked_empty_area || bg_response.secondary_clicked());
    let empty_area_click =
        clicked_item.is_none() && double_clicked_item.is_none() && bg_response.clicked();

    InteractionResult {
        clicked_item,
        double_clicked_item,
        secondary_clicked_item,
        empty_area_click,
        empty_area_secondary_click,
        toggled_group,
    }
}

fn grouped_list_rectangle_metrics(
    ctx: &ListViewContext,
    row_height: f32,
    content_width: f32,
    content_height: f32,
) -> GroupedRectangleMetrics {
    let mut sections = Vec::new();
    let mut content_y = 0.0;
    for section in &ctx.group_projection.sections {
        content_y += GROUP_HEADER_HEIGHT;
        if !ctx.collapsed_groups.contains(&section.key) {
            sections.push(GroupedRectangleSection {
                item_indices: section.item_indices.clone(),
                origin: egui::pos2(0.0, content_y),
            });
            content_y += section.item_indices.len() as f32 * row_height;
        }
        content_y += GROUP_GAP;
    }
    let sections: std::sync::Arc<[GroupedRectangleSection]> = sections.into();
    GroupedRectangleMetrics {
        view: RectangleSelectionView::List,
        projection_identity: GroupedProjectionIdentity::new(sections.clone(), ctx.items.len()),
        sections,
        layout: GroupedRectangleLayout::List { row_height },
        item_count: ctx.items.len(),
        content_width,
        content_height,
    }
}

fn grouped_content_height(ctx: &ListViewContext, row_height: f32) -> f32 {
    ctx.group_projection
        .sections
        .iter()
        .map(|section| {
            GROUP_HEADER_HEIGHT
                + if ctx.collapsed_groups.contains(&section.key) {
                    0.0
                } else {
                    section.item_indices.len() as f32 * row_height
                }
                + GROUP_GAP
        })
        .sum()
}

fn grouped_item_top(ctx: &ListViewContext, selected_index: usize, row_height: f32) -> Option<f32> {
    let mut top = 0.0;
    for section in &ctx.group_projection.sections {
        top += GROUP_HEADER_HEIGHT;
        if ctx.collapsed_groups.contains(&section.key) {
            top += GROUP_GAP;
            continue;
        }
        if let Ok(position) = section.item_indices.binary_search(&selected_index) {
            return Some(top + position as f32 * row_height);
        }
        top += section.item_indices.len() as f32 * row_height + GROUP_GAP;
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn render_grouped_virtualized(
    child_ui: &mut Ui,
    ctx: &mut ListViewContext,
    ops: &mut dyn ListViewOperations,
    content_min: egui::Pos2,
    current_scroll: f32,
    available_w: f32,
    row_height: f32,
    col_widths: &ColumnWidths,
    viewport_h: f32,
    clicked_item: &mut Option<usize>,
    double_clicked_item: &mut Option<usize>,
    secondary_clicked_item: &mut Option<usize>,
    secondary_clicked_empty_area: &mut bool,
    toggled_group: &mut Option<GroupKey>,
) {
    let mut content_y = 0.0;
    let mut visible_min = usize::MAX;
    let mut visible_max = 0usize;
    for section in &ctx.group_projection.sections {
        if content_y > current_scroll + viewport_h + 3.0 * row_height {
            break;
        }
        let key = &section.key;
        let item_count = section.item_indices.len();
        let collapsed = ctx.collapsed_groups.contains(key);
        let header_rect = Rect::from_min_size(
            egui::pos2(content_min.x, content_min.y + content_y - current_scroll),
            egui::vec2(available_w, GROUP_HEADER_HEIGHT),
        );
        if child_ui.is_rect_visible(header_rect)
            && render_group_header(child_ui, header_rect, key, item_count, collapsed).clicked()
        {
            *toggled_group = Some(key.clone());
        }
        content_y += GROUP_HEADER_HEIGHT;

        if !collapsed {
            let first =
                (((current_scroll - content_y) / row_height).floor() as isize - 3).max(0) as usize;
            let last = (((current_scroll + viewport_h - content_y) / row_height).ceil() as isize
                + 3)
            .max(0) as usize;
            for position in first..last.min(item_count) {
                let index = section.item_indices[position];
                let Some(item) = ctx.items.get(index) else {
                    continue;
                };
                let item_rect = Rect::from_min_size(
                    egui::pos2(
                        content_min.x,
                        content_min.y + content_y + position as f32 * row_height - current_scroll,
                    ),
                    egui::vec2(available_w, row_height),
                );
                let visible =
                    child_ui.is_visible() && rows::is_visible(item_rect, child_ui.clip_rect());
                if visible {
                    ctx.autofit_visible_indices.push(index);
                    visible_min = visible_min.min(index);
                    visible_max = visible_max.max(index);
                    ctx.visible_group_paths.push((index, item.path.clone()));
                }
                render_list_item(
                    child_ui,
                    index,
                    position,
                    item,
                    item_rect,
                    ctx,
                    ops,
                    clicked_item,
                    double_clicked_item,
                    secondary_clicked_item,
                    secondary_clicked_empty_area,
                    col_widths,
                    visible,
                );
            }
            content_y += item_count as f32 * row_height;
        }
        content_y += GROUP_GAP;
    }
    *ctx.visible_index_range = (visible_min != usize::MAX).then_some((visible_min, visible_max));
}

/// Regular virtualized rendering with adaptive overscan
#[allow(clippy::too_many_arguments)]
fn render_regular_virtualized(
    child_ui: &mut Ui,
    ctx: &mut ListViewContext,
    ops: &mut dyn ListViewOperations,
    content_min: egui::Pos2,
    current_scroll: f32,
    total_rows: usize,
    available_w: f32,
    row_height: f32,
    col_widths: &ColumnWidths,
    is_scrolling: bool,
    clicked_item: &mut Option<usize>,
    double_clicked_item: &mut Option<usize>,
    secondary_clicked_item: &mut Option<usize>,
    secondary_clicked_empty_area: &mut bool,
) {
    let clip = child_ui.clip_rect();
    let (visible_range, render) = rows::ranges(
        current_scroll + (clip.top() - content_min.y),
        if clip.is_positive() {
            clip.height()
        } else {
            0.0
        },
        row_height,
        total_rows,
        is_scrolling,
    );
    *ctx.visible_index_range = visible_range;
    for i in render {
        let item = &ctx.items[i];
        let item_rect = Rect::from_min_size(
            egui::pos2(
                content_min.x,
                content_min.y + (i as f32 * row_height) - current_scroll,
            ),
            egui::vec2(available_w, row_height),
        );

        let visible = child_ui.is_visible() && rows::is_visible(item_rect, child_ui.clip_rect());
        if visible {
            ctx.autofit_visible_indices.push(i);
        }

        render_list_item(
            child_ui,
            i,
            i,
            item,
            item_rect,
            ctx,
            ops,
            clicked_item,
            double_clicked_item,
            secondary_clicked_item,
            secondary_clicked_empty_area,
            col_widths,
            visible,
        );
    }
}
