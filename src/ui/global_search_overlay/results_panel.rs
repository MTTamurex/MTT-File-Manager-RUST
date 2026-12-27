use crate::app::global_search_state::RowOrder;
use crate::app::shortcuts::ShortcutAction;
use crate::app::state::ImageViewerApp;
use eframe::egui;
use rust_i18n::t;
use std::time::{Duration, Instant};

use super::actions::{self, ResultAction};
use super::layout::TOOLBAR_HEIGHT;
use super::query_dispatch::deadline_reached;
use super::scrollbar;
use super::{result_row, results_toolbar, search_status, tagged_results};

const SCROLL_SENSITIVITY: f32 = 5.0;
const ACTIVE_SCROLL_WINDOW_MS: u64 = 80;
const SCROLL_RENDER_OVERSCAN: usize = 1;
const SEARCHING_INDICATOR_DELAY: Duration = Duration::from_millis(300);

/// The results toolbar, then the rows (or the search state) in `rect`.
pub(super) fn render_results_panel(
    ui: &mut egui::Ui,
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    rect: egui::Rect,
    hover_color: egui::Color32,
) {
    if app.global_search.regex_error.is_none()
        && (!app.global_search.loading || !app.global_search.results.is_empty())
    {
        tagged_results::ensure_for_active_filter(app);
    }
    let rename_active_at_frame_start = app.global_search.rename_state.is_some();

    let filtered_indices = if app.global_search.everything_view.is_active() {
        // Everything filters and sorts; its rows are shown as they come.
        RowOrder::Rows(app.global_search.result_count())
    } else {
        // Use cached sorted indices to avoid O(N) recomputation every frame.
        // Take ownership temporarily to avoid cloning; put back at the end.
        app.global_search.ensure_sorted_indices(
            app.tag_assignments_normalized.as_ref(),
            app.tag_assignments_epoch,
            &app.expanded_global_tag_filter(),
        );
        RowOrder::Indices(std::mem::take(&mut app.global_search.cached_sorted_indices))
    };
    let popup_open = app.global_search.saved.popup.is_some();
    let context_menu_open = app.context_menu.is_open || popup_open;
    let refreshing = !app.global_search.can_act_on_search_results();

    let toolbar_rect =
        egui::Rect::from_min_size(rect.min, egui::vec2(rect.width(), TOOLBAR_HEIGHT));
    if results_toolbar::render(ui, app, toolbar_rect, filtered_indices.len()) {
        // Keep the same row at the top when the row height changes.
        let search = &mut app.global_search;
        let previous = result_row::row_height(!search.view.compact_rows);
        search.scroll_offset_y *= result_row::row_height(search.view.compact_rows) / previous;
        search.last_scroll_offset_y = search.scroll_offset_y;
        scrollbar::set_visual_scroll(ui, search.scroll_offset_y, search.results_generation);
    }
    let row_height = result_row::row_height(app.global_search.view.compact_rows);
    let list_rect =
        egui::Rect::from_min_max(egui::pos2(rect.left(), toolbar_rect.bottom()), rect.max);

    if filtered_indices.is_empty() || app.global_search.query.is_empty() {
        let search = &mut app.global_search;
        let waiting = !search.query.is_empty()
            && (search.loading || search.tagged_results_inflight.is_some());
        let waiting_visible = waiting
            && searching_indicator_visible(
                ctx,
                &mut search.empty_results_loading_since,
                Instant::now(),
            );
        if !waiting {
            search.empty_results_loading_since = None;
        }
        search.cached_sorted_indices = filtered_indices.into_indices();
        if let Some(state) = search_status::empty_state(search, waiting, waiting_visible) {
            if state == search_status::EmptyState::Start
                && !search.loading
                && !search.saved.entries.is_empty()
            {
                super::saved_searches::quick_access(ui, app, list_rect);
            } else {
                search_status::render(ui, list_rect, state);
            }
        }
        return;
    }
    app.global_search.empty_results_loading_since = None;

    app.global_search.retain_valid_result_selection();
    app.global_search
        .selected_indices
        .retain(|idx| filtered_indices.contains(*idx));
    if app
        .global_search
        .rename_state
        .as_ref()
        .is_some_and(|rename| !filtered_indices.contains(rename.source_index))
    {
        app.global_search.rename_state = None;
        app.global_search.interaction_target =
            crate::app::global_search_state::GlobalSearchInteractionTarget::Results;
    }
    if app
        .global_search
        .selected_index
        .is_some_and(|idx| !filtered_indices.contains(idx))
    {
        app.global_search.selected_index =
            app.global_search.selected_indices.iter().copied().next();
    }

    // --- MANUAL VIRTUALIZATION (same approach as list view) ---
    let total_rows = filtered_indices.len();
    let total_content_height = total_rows as f32 * row_height;
    let viewport_rect = list_rect.shrink2(egui::vec2(4.0, 2.0));
    let viewport_h = viewport_rect.height();

    // Keyboard navigation: Arrow Up/Down move selected_index within filtered results.
    {
        let arrow_down = ctx.input(|i| i.key_pressed(egui::Key::ArrowDown));
        let arrow_up = ctx.input(|i| i.key_pressed(egui::Key::ArrowUp));
        let page_down = ctx.input(|i| i.key_pressed(egui::Key::PageDown));
        let page_up = ctx.input(|i| i.key_pressed(egui::Key::PageUp));

        if !refreshing
            && keyboard_actions_allowed(
                context_menu_open,
                rename_active_at_frame_start || app.global_search.rename_state.is_some(),
            )
            && (arrow_down || arrow_up || page_down || page_up)
            && !filtered_indices.is_empty()
        {
            let current_filtered_pos = app
                .global_search
                .selected_index
                .and_then(|sel| filtered_indices.position(sel));

            let page_step = ((viewport_h / row_height).floor() as usize).max(1);
            let new_filtered_pos = if arrow_down {
                match current_filtered_pos {
                    Some(pos) => (pos + 1).min(filtered_indices.len() - 1),
                    None => 0,
                }
            } else if arrow_up {
                match current_filtered_pos {
                    Some(pos) => pos.saturating_sub(1),
                    None => 0,
                }
            } else if page_down {
                match current_filtered_pos {
                    Some(pos) => (pos + page_step).min(filtered_indices.len() - 1),
                    None => 0,
                }
            } else {
                // page_up
                match current_filtered_pos {
                    Some(pos) => pos.saturating_sub(page_step),
                    None => 0,
                }
            };

            if let Some(index) = filtered_indices.get(new_filtered_pos) {
                app.global_search.select_single_result(index);
            }

            // Auto-scroll to keep selected item visible.
            let item_top = new_filtered_pos as f32 * row_height;
            let item_bottom = item_top + row_height;
            let scroll = &mut app.global_search.scroll_offset_y;
            if item_top < *scroll {
                *scroll = item_top.max(0.0);
            } else if item_bottom > *scroll + viewport_h {
                let max_scroll = (total_content_height - viewport_h).max(0.0);
                *scroll = (item_bottom - viewport_h).clamp(0.0, max_scroll);
            }
        }
    }

    let mut activate_result: Option<ResultAction> = None;

    // Reserve space for the scrollbar so rows don't extend underneath it.
    let has_scrollbar = total_content_height > viewport_h;
    let available_w = if has_scrollbar {
        viewport_rect.width() - crate::ui::floating_scrollbar::LANE_WIDTH
    } else {
        viewport_rect.width()
    };

    // Mouse wheel scroll (same x5 multiplier as list view).
    let pointer_over = ui
        .ctx()
        .pointer_hover_pos()
        .is_some_and(|pos| viewport_rect.contains(pos));
    if pointer_over && !popup_open && app.global_search.rename_state.is_none() {
        let scroll_interpolation_enabled = app.uses_scroll_interpolation();
        let viewport_h = viewport_rect.height();
        let delta = ui.input(|i| {
            if scroll_interpolation_enabled {
                i.smooth_scroll_delta.y
            } else {
                crate::ui::views::common::raw_wheel_delta(i, viewport_h).y
            }
        });
        if delta != 0.0 {
            app.global_search.scroll_offset_y -= delta * SCROLL_SENSITIVITY;
        }
    }

    // Clamp target scroll offset.
    let max_scroll = (total_content_height - viewport_h).max(0.0);
    app.global_search.scroll_offset_y = app.global_search.scroll_offset_y.clamp(0.0, max_scroll);

    if let Some(rename_position) = app
        .global_search
        .rename_state
        .as_ref()
        .and_then(|rename| filtered_indices.position(rename.source_index))
    {
        let item_top = rename_position as f32 * row_height;
        let item_bottom = item_top + row_height;
        app.global_search.scroll_offset_y = scroll_to_keep_row_visible(
            app.global_search.scroll_offset_y,
            item_top,
            item_bottom,
            viewport_h,
            max_scroll,
        );
        scrollbar::set_visual_scroll(
            ui,
            app.global_search.scroll_offset_y,
            app.global_search.results_generation,
        );
    }

    if (app.global_search.scroll_offset_y - app.global_search.last_scroll_offset_y).abs() > 0.1 {
        app.global_search.last_scroll_time = std::time::Instant::now();
        app.global_search.last_scroll_offset_y = app.global_search.scroll_offset_y;
    }

    let (current_scroll, scroll_delta) = scrollbar::compute_visual_scroll(
        ui,
        app.global_search.scroll_offset_y,
        viewport_h,
        app.global_search.results_generation,
        app.uses_scroll_interpolation(),
    );

    let has_recent_scroll_input = app.global_search.last_scroll_time.elapsed()
        < std::time::Duration::from_millis(ACTIVE_SCROLL_WINDOW_MS);
    let is_scrolling = has_recent_scroll_input || scroll_delta > 0.5;

    // Compute visible row range with adaptive overscan.
    let overscan: usize = if is_scrolling { 2 } else { 5 };
    let vis_min_row = ((current_scroll / row_height).floor() as usize).saturating_sub(overscan);
    let vis_max_row = (((current_scroll + viewport_h) / row_height).ceil() as usize) + overscan;
    let vis_max_row = vis_max_row.min(total_rows);
    let trim_rows = overscan.saturating_sub(SCROLL_RENDER_OVERSCAN);
    let tentative_render_min = if is_scrolling {
        vis_min_row.saturating_add(trim_rows)
    } else {
        vis_min_row
    };
    let tentative_render_max = if is_scrolling {
        vis_max_row.saturating_sub(trim_rows).min(total_rows)
    } else {
        vis_max_row
    };
    let (render_min_row, render_max_row) = if tentative_render_min < tentative_render_max {
        (tentative_render_min, tentative_render_max)
    } else {
        (vis_min_row, vis_max_row)
    };
    if app.global_search.everything_view.is_active() {
        // Read one screen ahead in both directions, so scrolling finds rows.
        let screen = ((viewport_h / row_height) as usize).max(1);
        app.global_search.everything_view.request_rows(
            render_min_row.saturating_sub(screen)..(render_max_row + screen).min(total_rows),
            ctx,
        );
        super::everything_list::pin_selection(&mut app.global_search, ctx);
    }
    let mut icon_request_budget = if is_scrolling { 2usize } else { 6usize };
    let labels = result_row::RowLabels {
        open: t!("search.open_file").into_owned(),
        show_in_folder: t!("search.open_folder").into_owned(),
    };

    // Clip child UI to viewport.
    let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(viewport_rect));
    child_ui.set_clip_rect(viewport_rect);
    if refreshing {
        // Old rows are a visual snapshot, not action targets for the new query.
        let opacity = child_ui.opacity();
        child_ui.disable();
        child_ui.set_opacity(opacity);
    }

    let content_min = viewport_rect.min;

    // Full row path for both idle and scrolling states. The HDD stutter was
    // coming from metadata and icon churn, not from drawing the widgets.
    for i in render_min_row..render_max_row {
        let Some(source_idx) = filtered_indices.get(i) else {
            continue;
        };

        let item_rect = egui::Rect::from_min_size(
            egui::pos2(
                content_min.x,
                content_min.y + (i as f32 * row_height) - current_scroll,
            ),
            egui::vec2(available_w, row_height),
        );

        result_row::render_result_row(
            &mut child_ui,
            app,
            ctx,
            source_idx,
            &filtered_indices,
            item_rect,
            hover_color,
            &mut icon_request_budget,
            &labels,
            &mut activate_result,
        );
    }

    // The list view's scroll bar.
    if app.global_search.rename_state.is_none() {
        crate::ui::floating_scrollbar::show(
            ui,
            ui.id().with("global_search_scrollbar"),
            viewport_rect,
            total_content_height,
            max_scroll,
            current_scroll,
            &mut app.global_search.scroll_offset_y,
        );
    }

    if activate_result.is_none()
        && !refreshing
        && keyboard_actions_allowed(
            context_menu_open,
            rename_active_at_frame_start || app.global_search.rename_state.is_some(),
        )
        && app.global_search.interaction_target
            == crate::app::global_search_state::GlobalSearchInteractionTarget::Results
    {
        activate_result = super::keyboard::selection_action(
            &mut app.global_search,
            &app.shortcuts,
            ctx,
            &filtered_indices,
        );
    }

    // Preview shortcut (Space by default) opens the file with the internal viewer.
    if activate_result.is_none()
        && !refreshing
        && keyboard_actions_allowed(
            context_menu_open,
            rename_active_at_frame_start || app.global_search.rename_state.is_some(),
        )
        && app.global_search.interaction_target
            == crate::app::global_search_state::GlobalSearchInteractionTarget::Results
        && app
            .shortcuts
            .is_triggered(ShortcutAction::PreviewSelected, ctx)
        && super::keyboard::result_keys_allowed(ctx)
        && !filtered_indices.is_empty()
    {
        let selected_idx = app
            .global_search
            .selected_index
            .filter(|idx| filtered_indices.contains(*idx))
            .or(filtered_indices.first())
            .unwrap_or_default();
        app.global_search.select_single_result(selected_idx);

        if let Some(full_path) = app
            .global_search
            .result(selected_idx)
            .filter(|r| !r.is_dir)
            .map(|r| r.full_path.clone())
        {
            activate_result = Some(ResultAction::PreviewFile(full_path));
        }
    }

    // Enter opens selected result (or the first visible one when none is selected).
    if activate_result.is_none()
        && !refreshing
        && keyboard_actions_allowed(
            context_menu_open,
            rename_active_at_frame_start || app.global_search.rename_state.is_some(),
        )
        && ctx.input(|i| i.key_pressed(egui::Key::Enter))
        && super::keyboard::result_keys_allowed(ctx)
        && !filtered_indices.is_empty()
    {
        let selected_idx = app
            .global_search
            .selected_index
            .filter(|idx| filtered_indices.contains(*idx))
            .or(filtered_indices.first())
            .unwrap_or_default();
        app.global_search.select_single_result(selected_idx);

        if let Some((full_path, is_dir)) = app
            .global_search
            .result(selected_idx)
            .map(|r| (r.full_path.clone(), r.is_dir))
        {
            activate_result = Some(ResultAction::OpenFolder(full_path, is_dir));
        }
    }

    // Restore the taken Vec so the cache is valid for the next frame.
    app.global_search.cached_sorted_indices = filtered_indices.into_indices();

    if let Some(action) = activate_result.filter(|_| !refreshing) {
        match action {
            ResultAction::OpenFile(full_path, is_dir) => {
                actions::open_file_with_default(app, &full_path, is_dir);
            }
            ResultAction::OpenFolder(full_path, is_dir) => {
                actions::activate_search_result(app, &full_path, is_dir);
            }
            ResultAction::PreviewFile(full_path) => {
                actions::preview_search_result(app, &full_path);
            }
            ResultAction::Copy(paths) => actions::copy_search_results(app, &paths),
            ResultAction::Cut(paths) => actions::cut_search_results(app, &paths),
            ResultAction::Delete(paths, permanently) => {
                app.delete_global_search_paths(&paths, permanently)
            }
            ResultAction::BeginRename(source_index) => {
                actions::begin_search_result_rename(app, source_index);
            }
            ResultAction::CommitRename(path, new_name) => {
                actions::commit_search_result_rename(app, path, new_name);
            }
        }
    }
}

fn keyboard_actions_allowed(context_menu_open: bool, rename_active: bool) -> bool {
    !context_menu_open && !rename_active
}

fn searching_indicator_visible(
    ctx: &egui::Context,
    loading_since: &mut Option<Instant>,
    now: Instant,
) -> bool {
    let started_at = *loading_since.get_or_insert(now);
    deadline_reached(ctx, started_at + SEARCHING_INDICATOR_DELAY, now)
}

fn scroll_to_keep_row_visible(
    current_scroll: f32,
    item_top: f32,
    item_bottom: f32,
    viewport_height: f32,
    max_scroll: f32,
) -> f32 {
    if item_top < current_scroll {
        item_top.clamp(0.0, max_scroll)
    } else if item_bottom > current_scroll + viewport_height {
        (item_bottom - viewport_height).clamp(0.0, max_scroll)
    } else {
        current_scroll
    }
}

#[cfg(test)]
mod tests {
    use super::{
        keyboard_actions_allowed, scroll_to_keep_row_visible, searching_indicator_visible,
        SEARCHING_INDICATOR_DELAY,
    };
    use crate::app::global_search_state::GlobalSearchTagFilter;
    use crate::workers::tagged_results_worker::{
        normalize_search_path_key, path_name_matches_query, tag_filter_matches_ids,
    };

    #[test]
    fn searching_indicator_only_appears_after_the_delay() {
        let ctx = eframe::egui::Context::default();
        let now = std::time::Instant::now();
        let mut loading_since = None;

        assert!(!searching_indicator_visible(&ctx, &mut loading_since, now));
        assert!(!searching_indicator_visible(
            &ctx,
            &mut loading_since,
            now + SEARCHING_INDICATOR_DELAY - std::time::Duration::from_millis(1),
        ));
        assert!(searching_indicator_visible(
            &ctx,
            &mut loading_since,
            now + SEARCHING_INDICATOR_DELAY,
        ));
    }
    use std::path::Path;

    #[test]
    fn tag_filter_selected_matches_any_required_id() {
        let filter = GlobalSearchTagFilter::Selected(vec![2, 5]);
        assert!(tag_filter_matches_ids(&filter, &[1, 5]));
        assert!(!tag_filter_matches_ids(&filter, &[1, 3]));
    }

    #[test]
    fn tagged_path_query_uses_file_name_tokens() {
        let mut matcher = mtt_search_protocol::search_pattern::SearchPattern::from("file txt")
            .compile()
            .unwrap();
        assert!(
            path_name_matches_query(Path::new(r"C:\Documents\file notes.txt"), &mut matcher)
                .unwrap()
        );
        assert!(!path_name_matches_query(Path::new(r"C:\Files\notes.txt"), &mut matcher).unwrap());
    }

    #[test]
    fn search_path_key_matches_verbatim_and_regular_paths() {
        assert_eq!(
            normalize_search_path_key(r"\\?\C:\Docs\Emma.txt"),
            normalize_search_path_key(r"C:\Docs\Emma.txt")
        );
    }

    #[test]
    fn context_menu_blocks_result_keyboard_actions() {
        assert!(!keyboard_actions_allowed(true, false));
        assert!(!keyboard_actions_allowed(false, true));
        assert!(keyboard_actions_allowed(false, false));
    }

    #[test]
    fn rename_scroll_keeps_row_inside_viewport() {
        assert_eq!(
            scroll_to_keep_row_visible(200.0, 100.0, 146.0, 300.0, 900.0),
            100.0
        );
        assert_eq!(
            scroll_to_keep_row_visible(0.0, 500.0, 546.0, 300.0, 900.0),
            246.0
        );
        assert_eq!(
            scroll_to_keep_row_visible(100.0, 150.0, 196.0, 300.0, 900.0),
            100.0
        );
    }
}
