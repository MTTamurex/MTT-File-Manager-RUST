use super::prefetch::GroupedPrefetchCandidate;
use super::{item_renderer, GridViewContext};
use crate::application::grouping::GroupKey;
use crate::ui::cache::FxHashSet;
use crate::ui::views::group_header::{render_group_header, GROUP_GAP, GROUP_HEADER_HEIGHT};
use eframe::egui::{self, Rect, Ui};
use rust_i18n::t;
use std::path::PathBuf;

const LOADING_SET_CLEANUP_THRESHOLD: usize = 80;

#[allow(clippy::too_many_arguments)]
pub(super) fn render_virtualized_grid(
    ui: &mut Ui,
    ctx: &mut GridViewContext,
    viewport_rect: Rect,
    viewport_h: f32,
    current_scroll: f32,
    total_rows: usize,
    count: usize,
    cols: usize,
    padding: f32,
    item_w: f32,
    item_h: f32,
    available_w: f32,
    virtual_cell_h: f32,
    is_scrolling: bool,
    clicked_item: &mut Option<usize>,
    double_clicked_item: &mut Option<usize>,
    secondary_clicked_item: &mut Option<usize>,
    toggled_group: &mut Option<GroupKey>,
    grouped_prefetch_candidates: &mut Vec<GroupedPrefetchCandidate>,
) -> Option<(usize, usize)> {
    let t_total = std::time::Instant::now();
    let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(viewport_rect));
    child_ui.set_clip_rect(viewport_rect);
    let content_min = viewport_rect.min;

    if ctx.group_projection.is_grouped() {
        render_grouped_sections(
            &mut child_ui,
            ctx,
            content_min,
            viewport_h,
            current_scroll,
            cols,
            padding,
            item_w,
            item_h,
            available_w,
            virtual_cell_h,
            is_scrolling,
            clicked_item,
            double_clicked_item,
            secondary_clicked_item,
            toggled_group,
            grouped_prefetch_candidates,
        );
        cleanup_grouped_loading_set(ctx, grouped_prefetch_candidates);
        return None;
    }

    let vis_min_row = (current_scroll / virtual_cell_h).floor() as usize;
    let vis_max_row = ((current_scroll + viewport_h) / virtual_cell_h).ceil() as usize;
    let visible_rows_range = Some((vis_min_row, vis_max_row));

    cleanup_loading_set(ctx, vis_min_row, vis_max_row, total_rows, cols, count);
    let t_after_cleanup = std::time::Instant::now();

    let overscan = if ctx.frame_time_peak_ms > 80.0 && !is_scrolling {
        // Recovering from inactivity wake — minimize off-screen work
        // But allow normal overscan while scrolling to prevent pop-in
        1
    } else if is_scrolling {
        if ctx.scroll_predictor.velocity > 5.0 {
            3
        } else {
            2
        }
    } else {
        // Idle (view not scrolling): 1-row overscan.
        // Previously 4 rows caused 4×cols×2 ≈ 64 extra thumbnail requests that filled
        // the cache cap exactly (visible + overscan = cap), triggering a perpetual
        // evict→re-upload cycle. Reduced to 1: visible(~73) + overscan(~16) = ~89,
        // well below cap(~110), so no eviction pressure, while still pre-decoding
        // the adjacent rows to avoid blank thumbnails when scrolling.
        1
    };

    let loop_min_row = vis_min_row.saturating_sub(overscan);
    let loop_max_row = (vis_max_row + overscan).min(total_rows);

    if ctx.is_computer_view {
        render_computer_view_sections(
            &mut child_ui,
            ctx,
            content_min,
            viewport_h,
            current_scroll,
            cols,
            padding,
            item_w,
            item_h,
            available_w,
            virtual_cell_h,
            count,
            is_scrolling,
            clicked_item,
            double_clicked_item,
            secondary_clicked_item,
        );
    } else {
        render_standard_grid(
            &mut child_ui,
            ctx,
            content_min,
            current_scroll,
            cols,
            padding,
            item_w,
            item_h,
            virtual_cell_h,
            count,
            loop_min_row,
            loop_max_row,
            vis_min_row,
            vis_max_row,
            is_scrolling,
            clicked_item,
            double_clicked_item,
            secondary_clicked_item,
        );
    }

    let t_after_render = std::time::Instant::now();

    let total_ms = t_total.elapsed().as_millis();
    if total_ms > 120 {
        log::warn!(
            "[PERF-GRID-VIRTUAL] total={}ms cleanup={}ms render={}ms computer_view={} rows_loop={}..{} vis_rows={:?} items={} cols={} overscan={} scrolling={}",
            total_ms,
            t_after_cleanup.duration_since(t_total).as_millis(),
            t_after_render.duration_since(t_after_cleanup).as_millis(),
            ctx.is_computer_view,
            loop_min_row,
            loop_max_row,
            visible_rows_range,
            count,
            cols,
            overscan,
            is_scrolling,
        );
    }

    visible_rows_range
}

#[allow(clippy::too_many_arguments)]
fn render_grouped_sections(
    ui: &mut Ui,
    ctx: &mut GridViewContext,
    content_min: egui::Pos2,
    viewport_h: f32,
    current_scroll: f32,
    cols: usize,
    padding: f32,
    item_w: f32,
    item_h: f32,
    available_w: f32,
    virtual_cell_h: f32,
    is_scrolling: bool,
    clicked_item: &mut Option<usize>,
    double_clicked_item: &mut Option<usize>,
    secondary_clicked_item: &mut Option<usize>,
    toggled_group: &mut Option<GroupKey>,
    grouped_prefetch_candidates: &mut Vec<GroupedPrefetchCandidate>,
) {
    let mut content_y = 0.0;
    let mut visual_start = 0usize;
    let mut visible_min = usize::MAX;
    let mut visible_max = 0usize;
    let collect_prefetch_candidates =
        ctx.low_res_thumbnails_while_scrolling && !is_scrolling && !ctx.is_recycle_bin_view;
    for section_index in 0..ctx.group_projection.sections.len() {
        let key = ctx.group_projection.sections[section_index].key.clone();
        let item_count = ctx.group_projection.sections[section_index]
            .item_indices
            .len();
        let collapsed = ctx.collapsed_groups.contains(&key);
        let section_visual_start = visual_start;
        visual_start += item_count;
        let header_rect = Rect::from_min_size(
            egui::pos2(
                content_min.x + padding,
                content_min.y + content_y - current_scroll,
            ),
            egui::vec2((available_w - padding).max(0.0), GROUP_HEADER_HEIGHT),
        );
        if ui.is_rect_visible(header_rect)
            && render_group_header(ui, header_rect, &key, item_count, collapsed).clicked()
        {
            *toggled_group = Some(key);
        }
        content_y += GROUP_HEADER_HEIGHT;

        if !collapsed {
            let row_count = item_count.div_ceil(cols);
            let first_row = (((current_scroll - content_y) / virtual_cell_h).floor() as isize - 2)
                .max(0) as usize;
            let last_row =
                (((current_scroll + viewport_h - content_y) / virtual_cell_h).ceil() as isize + 2)
                    .max(0) as usize;
            for row in first_row..last_row.min(row_count) {
                for col in 0..cols {
                    let position = row * cols + col;
                    if position >= item_count {
                        break;
                    }
                    let index = ctx.group_projection.sections[section_index].item_indices[position];
                    if index >= ctx.items.len() {
                        continue;
                    }
                    let item_rect = Rect::from_min_size(
                        egui::pos2(
                            content_min.x + col as f32 * (item_w + padding) + padding,
                            content_min.y + content_y + row as f32 * virtual_cell_h + padding
                                - current_scroll,
                        ),
                        egui::vec2(item_w, item_h),
                    );
                    let (is_visible, distance) =
                        grouped_item_thumbnail_visibility(item_rect, ui.clip_rect());
                    if is_visible {
                        visible_min = visible_min.min(index);
                        visible_max = visible_max.max(index);
                        ctx.visible_group_paths
                            .push((index, ctx.items[index].path.clone()));
                    } else if collect_prefetch_candidates {
                        grouped_prefetch_candidates.push(GroupedPrefetchCandidate {
                            item_index: index,
                            visual_index: section_visual_start + position,
                            distance,
                        });
                    }
                    item_renderer::render_grid_item(
                        ui,
                        index,
                        section_visual_start + position,
                        &ctx.items[index],
                        item_rect,
                        ctx,
                        clicked_item,
                        double_clicked_item,
                        secondary_clicked_item,
                        is_scrolling,
                        is_visible,
                    );
                }
            }
            content_y += row_count as f32 * virtual_cell_h + padding;
        }
        content_y += GROUP_GAP;
    }
    *ctx.visible_index_range = (visible_min != usize::MAX).then_some((visible_min, visible_max));
}

fn grouped_item_thumbnail_visibility(item_rect: Rect, viewport_rect: Rect) -> (bool, f32) {
    if item_rect.intersects(viewport_rect) {
        return (true, 0.0);
    }

    let vertical_distance = if item_rect.bottom() < viewport_rect.top() {
        viewport_rect.top() - item_rect.bottom()
    } else if item_rect.top() > viewport_rect.bottom() {
        item_rect.top() - viewport_rect.bottom()
    } else {
        0.0
    };
    let horizontal_distance = if item_rect.right() < viewport_rect.left() {
        viewport_rect.left() - item_rect.right()
    } else if item_rect.left() > viewport_rect.right() {
        item_rect.left() - viewport_rect.right()
    } else {
        0.0
    };
    (false, vertical_distance + horizontal_distance)
}

fn cleanup_grouped_loading_set(
    ctx: &mut GridViewContext,
    grouped_prefetch_candidates: &[GroupedPrefetchCandidate],
) {
    let keep_paths: FxHashSet<&PathBuf> = ctx
        .visible_group_paths
        .iter()
        .map(|(_, path)| path)
        .chain(
            grouped_prefetch_candidates
                .iter()
                .filter_map(|candidate| ctx.items.get(candidate.item_index).map(|item| &item.path)),
        )
        .chain(ctx.selected_file.into_iter().map(|item| &item.path))
        .collect();
    let stale_paths = grouped_stale_loading_paths(
        ctx.loading_set,
        &keep_paths,
        ctx.shared_visible_paths.as_ref(),
    );
    let cancelled_paths = ctx.thumbnail_queue.cancel_normal_paths(&stale_paths);
    for path in cancelled_paths {
        ctx.loading_set.remove(&path);
    }
}

fn grouped_stale_loading_paths(
    loading_set: &FxHashSet<PathBuf>,
    keep_paths: &FxHashSet<&PathBuf>,
    shared_visible_paths: Option<&FxHashSet<PathBuf>>,
) -> Vec<PathBuf> {
    if loading_set.len() <= LOADING_SET_CLEANUP_THRESHOLD {
        return Vec::new();
    }

    loading_set
        .iter()
        .filter(|path| {
            !keep_paths.contains(*path)
                && !shared_visible_paths.is_some_and(|visible_paths| visible_paths.contains(*path))
        })
        .cloned()
        .collect()
}

fn cleanup_loading_set(
    ctx: &mut GridViewContext,
    vis_min_row: usize,
    vis_max_row: usize,
    total_rows: usize,
    cols: usize,
    count: usize,
) {
    // Skip cleanup when the set is small or items are still loading in batches.
    // Raising the threshold avoids rebuilding a HashSet every frame during the
    // initial folder load burst (when loading_set grows rapidly from 0 → 200).
    if ctx.loading_set.len() <= LOADING_SET_CLEANUP_THRESHOLD {
        return;
    }

    let cleanup_margin = 8;
    let keep_min_row = vis_min_row.saturating_sub(cleanup_margin);
    let keep_max_row = (vis_max_row + cleanup_margin).min(total_rows);

    let keep_start_idx = keep_min_row * cols;
    let keep_end_idx = (keep_max_row * cols).min(count);

    let keep_paths: FxHashSet<&PathBuf> = (keep_start_idx..keep_end_idx)
        .flat_map(|idx| {
            let item = &ctx.items[idx];
            std::iter::once(&item.path).chain(item.folder_cover.iter())
        })
        .collect();
    ctx.loading_set.retain(|path| {
        keep_paths.contains(path)
            || ctx
                .shared_visible_paths
                .as_ref()
                .is_some_and(|visible_paths| visible_paths.contains(path))
    });
}

#[allow(clippy::too_many_arguments)]
fn render_computer_view_sections(
    ui: &mut Ui,
    ctx: &mut GridViewContext,
    content_min: egui::Pos2,
    viewport_h: f32,
    current_scroll: f32,
    cols: usize,
    padding: f32,
    item_w: f32,
    item_h: f32,
    available_w: f32,
    virtual_cell_h: f32,
    _count: usize,
    is_scrolling: bool,
    clicked_item: &mut Option<usize>,
    double_clicked_item: &mut Option<usize>,
    secondary_clicked_item: &mut Option<usize>,
) {
    let mut current_y = content_min.y - current_scroll;

    // PERFORMANCE: Use pre-computed indices from view_setup (computed once on items change, not per frame)
    let local_indices = ctx.computer_local_indices;
    let network_indices = ctx.computer_network_indices;

    render_section_indices(
        ui,
        ctx,
        &t!("sidebar.local_disks"),
        local_indices,
        &mut current_y,
        content_min,
        viewport_h,
        cols,
        padding,
        item_w,
        item_h,
        available_w,
        virtual_cell_h,
        is_scrolling,
        clicked_item,
        double_clicked_item,
        secondary_clicked_item,
    );
    render_section_indices(
        ui,
        ctx,
        &t!("sidebar.network_drives"),
        network_indices,
        &mut current_y,
        content_min,
        viewport_h,
        cols,
        padding,
        item_w,
        item_h,
        available_w,
        virtual_cell_h,
        is_scrolling,
        clicked_item,
        double_clicked_item,
        secondary_clicked_item,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_section_indices(
    ui: &mut Ui,
    ctx: &mut GridViewContext,
    title: &str,
    indices: &[usize],
    start_y: &mut f32,
    content_min: egui::Pos2,
    viewport_h: f32,
    cols: usize,
    padding: f32,
    item_w: f32,
    item_h: f32,
    available_w: f32,
    virtual_cell_h: f32,
    is_scrolling: bool,
    clicked_item: &mut Option<usize>,
    double_clicked_item: &mut Option<usize>,
    secondary_clicked_item: &mut Option<usize>,
) {
    let section_count = indices.len();
    if section_count == 0 {
        return;
    }

    let header_h = 25.0;
    if *start_y + header_h > content_min.y && *start_y < content_min.y + viewport_h {
        let header_x = content_min.x + padding;
        let header_w = (available_w - padding).max(0.0);
        let header_rect = Rect::from_min_size(
            egui::pos2(header_x, *start_y),
            egui::vec2(header_w, header_h),
        );
        let mut header_ui = ui.new_child(egui::UiBuilder::new().max_rect(header_rect));
        item_renderer::render_section_header(&mut header_ui, title);
    }
    *start_y += header_h;

    let rows = (section_count as f32 / cols as f32).ceil() as usize;
    let section_h = rows as f32 * virtual_cell_h + padding;

    if *start_y + section_h > content_min.y && *start_y < content_min.y + viewport_h {
        for (section_arr_idx, &real_idx) in indices.iter().enumerate() {
            let row = section_arr_idx / cols;
            let col_idx = section_arr_idx % cols;

            let item_y = *start_y + row as f32 * virtual_cell_h + padding;
            if item_y + item_h > content_min.y && item_y < content_min.y + viewport_h {
                let x_pos = col_idx as f32 * (item_w + padding) + padding;
                let item_rect = Rect::from_min_size(
                    egui::pos2(content_min.x + x_pos, item_y),
                    egui::vec2(item_w, item_h),
                );
                // SAFETY: computer_local_indices / computer_network_indices are pre-computed
                // from the full items list. When a local search/filter replaces self.items
                // with a smaller subset, these indices become stale and can be out of bounds.
                // Skip the item instead of panicking.
                if real_idx >= ctx.items.len() {
                    continue;
                }
                let item = &ctx.items[real_idx];
                item_renderer::render_grid_item(
                    ui,
                    real_idx,
                    real_idx,
                    item,
                    item_rect,
                    ctx,
                    clicked_item,
                    double_clicked_item,
                    secondary_clicked_item,
                    is_scrolling,
                    true,
                );
            }
        }
    }

    *start_y += section_h;
}

#[allow(clippy::too_many_arguments)]
fn render_standard_grid(
    ui: &mut Ui,
    ctx: &mut GridViewContext,
    content_min: egui::Pos2,
    current_scroll: f32,
    cols: usize,
    padding: f32,
    item_w: f32,
    item_h: f32,
    virtual_cell_h: f32,
    count: usize,
    loop_min_row: usize,
    loop_max_row: usize,
    vis_min_row: usize,
    vis_max_row: usize,
    is_scrolling: bool,
    clicked_item: &mut Option<usize>,
    double_clicked_item: &mut Option<usize>,
    secondary_clicked_item: &mut Option<usize>,
) {
    let t_start = std::time::Instant::now();
    let mut rendered_items = 0usize;
    let mut slow_items: Vec<(usize, String, bool, u128)> = Vec::new();

    let visible_start = vis_min_row.max(loop_min_row);
    let visible_end = vis_max_row.min(loop_max_row);

    // Render visible rows before overscan rows so visible thumbnails get the
    // per-frame request budget first. This avoids a top-left pop-in pattern
    // after cache flush/restore where off-screen rows above the viewport could
    // consume the request cap while the first visible cells briefly showed the
    // generic file icon.
    let first_visible_index = (visible_start * cols).min(count.saturating_sub(1));
    let last_visible_index = (visible_end * cols).min(count).saturating_sub(1);
    if count > 0 {
        ctx.scroll_predictor
            .update(first_visible_index, last_visible_index);
    }
    {
        let mut render_row = |row: usize, allow_thumbnail_requests: bool| {
            for col in 0..cols {
                let index = row * cols + col;
                if index >= count {
                    return;
                }

                let x_pos = col as f32 * (item_w + padding) + padding;
                let y_pos = content_min.y + row as f32 * virtual_cell_h + padding - current_scroll;

                let item_rect = Rect::from_min_size(
                    egui::pos2(content_min.x + x_pos, y_pos),
                    egui::vec2(item_w, item_h),
                );

                let t_item = std::time::Instant::now();
                item_renderer::render_grid_item(
                    ui,
                    index,
                    index,
                    &ctx.items[index],
                    item_rect,
                    ctx,
                    clicked_item,
                    double_clicked_item,
                    secondary_clicked_item,
                    is_scrolling,
                    allow_thumbnail_requests,
                );
                let item_ms = t_item.elapsed().as_millis();
                if item_ms > 5 {
                    slow_items.push((
                        index,
                        ctx.items[index].name.clone(),
                        ctx.items[index].is_dir,
                        item_ms,
                    ));
                }
                rendered_items += 1;
            }
        };

        let row_batches = [
            (visible_start, visible_end, true, false),
            (loop_min_row, visible_start, false, false),
            (visible_end, loop_max_row, false, false),
        ];
        for (start_row, end_row, allow_thumbnail_requests, reverse_rows) in row_batches {
            if reverse_rows {
                for row in (start_row..end_row).rev() {
                    render_row(row, allow_thumbnail_requests);
                }
            } else {
                for row in start_row..end_row {
                    render_row(row, allow_thumbnail_requests);
                }
            }
        }
    }

    let elapsed_ms = t_start.elapsed().as_millis();
    if elapsed_ms > 120 {
        log::warn!(
            "[PERF-GRID-ITEMS] total={}ms rendered_items={} row_range={}..{} visible_rows={}..{} cols={} scrolling={} slow_items={}",
            elapsed_ms,
            rendered_items,
            loop_min_row,
            loop_max_row,
            visible_start,
            visible_end,
            cols,
            is_scrolling,
            slow_items.len(),
        );
        for (idx, name, is_dir, ms) in &slow_items {
            log::warn!(
                "[PERF-GRID-ITEM] idx={} name={:?} is_dir={} time={}ms",
                idx,
                name,
                is_dir,
                ms,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_thumbnail_visibility_excludes_overscan_cells() {
        let viewport = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(100.0, 100.0));
        let visible = Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(20.0, 20.0));
        let above = Rect::from_min_size(egui::pos2(10.0, -30.0), egui::vec2(20.0, 10.0));
        let below = Rect::from_min_size(egui::pos2(10.0, 115.0), egui::vec2(20.0, 10.0));

        assert_eq!(
            grouped_item_thumbnail_visibility(visible, viewport),
            (true, 0.0)
        );
        assert_eq!(
            grouped_item_thumbnail_visibility(above, viewport),
            (false, 20.0)
        );
        assert_eq!(
            grouped_item_thumbnail_visibility(below, viewport),
            (false, 15.0)
        );
    }

    #[test]
    fn grouped_loading_cleanup_only_selects_paths_outside_current_work() {
        let visible = PathBuf::from("visible.jpg");
        let prefetch = PathBuf::from("prefetch.jpg");
        let shared = PathBuf::from("shared.jpg");
        let mut loading_set: FxHashSet<_> = (0..=LOADING_SET_CLEANUP_THRESHOLD)
            .map(|index| PathBuf::from(format!("stale-{index}.jpg")))
            .collect();
        loading_set.extend([visible.clone(), prefetch.clone(), shared.clone()]);
        let keep_paths = FxHashSet::from_iter([&visible, &prefetch]);
        let shared_visible_paths = FxHashSet::from_iter([shared.clone()]);

        let stale_paths =
            grouped_stale_loading_paths(&loading_set, &keep_paths, Some(&shared_visible_paths));
        let mut expected_stale_paths = loading_set.clone();
        expected_stale_paths.remove(&visible);
        expected_stale_paths.remove(&prefetch);
        expected_stale_paths.remove(&shared);

        assert_eq!(
            stale_paths.into_iter().collect::<FxHashSet<_>>(),
            expected_stale_paths
        );
    }
}
