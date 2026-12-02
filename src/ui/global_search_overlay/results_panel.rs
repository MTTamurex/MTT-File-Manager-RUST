use crate::app::global_search_state::{GlobalSearchTagFilter, RegexSearchError};
use crate::app::shortcuts::ShortcutAction;
use crate::app::state::ImageViewerApp;
use crate::workers::global_search_worker::MAX_SEARCH_RESULTS;
use crate::workers::tagged_results_worker::{
    normalize_search_path_key, TaggedResultsCacheKey, TaggedResultsRequest,
};
use eframe::egui;
use mtt_search_protocol::search_pattern::{SearchMode, SearchPattern};
use rust_i18n::t;
use std::collections::HashSet;
use std::time::{Duration, Instant};

use super::actions::{self, ResultAction};
use super::query_dispatch::deadline_reached;
use super::result_row;
use super::scrollbar::{self, SCROLLBAR_GAP, SCROLLBAR_WIDTH};

const LOAD_MORE_STEP: u32 = 500;
/// Fewer visible rows than this, with more pages available, loads the next
/// page without a click.
const AUTO_FILL_ROWS: usize = 50;
const SCROLL_SENSITIVITY: f32 = 5.0;
const RESULTS_FOOTER_HEIGHT: f32 = 32.0;
const ACTIVE_SCROLL_WINDOW_MS: u64 = 80;
const SCROLL_RENDER_OVERSCAN: usize = 1;
const TAGGED_RESULTS_INJECTION_LIMIT: usize = 2_000;
const SEARCHING_INDICATOR_DELAY: Duration = Duration::from_millis(300);

const RESULT_ROW_HEIGHT: f32 = result_row::ROW_HEIGHT;

pub(super) fn render_results_panel(
    ui: &mut egui::Ui,
    app: &mut ImageViewerApp,
    ctx: &egui::Context,
    modal_max_height: f32,
    hover_color: egui::Color32,
) {
    if app.global_search.regex_error.is_none()
        && (!app.global_search.loading || !app.global_search.results.is_empty())
    {
        ensure_tagged_results_for_active_filter(app);
    }
    let rename_active_at_frame_start = app.global_search.rename_state.is_some();

    // Use cached sorted indices to avoid O(N) recomputation every frame.
    // Take ownership temporarily to avoid cloning; put back at the end.
    app.global_search.ensure_sorted_indices(
        app.tag_assignments_normalized.as_ref(),
        app.tag_assignments_epoch,
        &app.expanded_global_tag_filter(),
    );
    let filtered_indices = std::mem::take(&mut app.global_search.cached_sorted_indices);
    let context_menu_open = app.context_menu.is_open;
    let refreshing = app.global_search.refreshing_everything_results();

    let shows_load_more = !app.global_search.query.is_empty()
        && app.global_search.next_page.is_some()
        && !app.global_search.loading
        && app.global_search.pending_query_dispatch_at.is_none()
        && app.global_search.service_results_loaded < MAX_SEARCH_RESULTS;
    let shows_max_reached = app.global_search.service_results_loaded >= MAX_SEARCH_RESULTS
        && (app.global_search.next_page.is_some()
            || app.global_search.result_source
                == Some(crate::workers::global_search_worker::SearchSource::Everything));
    let loading_more = app.global_search.loading && app.global_search.requested_offset > 0;
    let footer_height = if shows_load_more || shows_max_reached || loading_more {
        RESULTS_FOOTER_HEIGHT
    } else {
        0.0
    };
    // Use modal_max_height as hard cap. 244 accounts for header+input+filters+sort+spacing above.
    let panel_height = (modal_max_height - 244.0).max(200.0 + footer_height);
    let results_height = (panel_height - footer_height).max(200.0);

    // Filters only the app can apply (created date, tags) may leave few of the
    // loaded rows on screen: keep loading pages until the list fills up.
    if shows_load_more
        && !app.global_search.results.is_empty()
        && filtered_indices.len() < AUTO_FILL_ROWS
    {
        let next_offset = app.global_search.service_results_loaded;
        let next_limit = LOAD_MORE_STEP.min(MAX_SEARCH_RESULTS.saturating_sub(next_offset));
        queue_load_more(app, next_offset, next_limit);
    }

    if filtered_indices.is_empty() || app.global_search.query.is_empty() {
        let search = &mut app.global_search;
        let empty_query = search.query.is_empty();
        let waiting = !empty_query && (search.loading || search.tagged_results_inflight.is_some());
        let message = if let Some(error) = search.regex_error {
            Some(match error {
                RegexSearchError::InvalidPattern => t!("search.regex_invalid"),
                RegexSearchError::MatchFailed => t!("search.regex_match_failed"),
                RegexSearchError::TimedOut => t!("search.regex_timed_out"),
                RegexSearchError::UnsupportedService => t!("search.regex_unsupported"),
            })
        } else if waiting {
            searching_indicator_visible(
                ctx,
                &mut search.empty_results_loading_since,
                Instant::now(),
            )
            .then(|| t!("search.searching"))
        } else {
            search.empty_results_loading_since = None;
            Some(if empty_query {
                t!("search.esc_to_close")
            } else if search.results.is_empty() {
                t!("search.no_results")
            } else {
                t!("search.no_results_filtered")
            })
        };

        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), results_height),
            egui::Layout::top_down(egui::Align::Center),
            |ui| {
                if let Some(message) = message {
                    ui.add_space(20.0);
                    let label = egui::RichText::new(message.to_string());
                    ui.label(if empty_query {
                        label.size(11.0).color(egui::Color32::from_gray(100))
                    } else {
                        label.color(egui::Color32::from_gray(120))
                    });
                }
            },
        );
        search.cached_sorted_indices = filtered_indices;
        return;
    }
    app.global_search.empty_results_loading_since = None;

    app.global_search.retain_valid_result_selection();
    app.global_search
        .selected_indices
        .retain(|idx| actions::filtered_contains(&filtered_indices, *idx));
    if app
        .global_search
        .rename_state
        .as_ref()
        .is_some_and(|rename| !actions::filtered_contains(&filtered_indices, rename.source_index))
    {
        app.global_search.rename_state = None;
        app.global_search.interaction_target =
            crate::app::global_search_state::GlobalSearchInteractionTarget::Results;
    }
    if app
        .global_search
        .selected_index
        .is_some_and(|idx| !actions::filtered_contains(&filtered_indices, idx))
    {
        app.global_search.selected_index =
            app.global_search.selected_indices.iter().copied().next();
    }

    // Header with count.
    ui.horizontal(|ui| {
        let shown_count = filtered_indices.len() as u64;
        let header_text = if refreshing {
            t!("search.searching").to_string()
        } else if app.global_search.regex_error == Some(RegexSearchError::TimedOut) {
            t!("search.regex_timed_out").to_string()
        } else if let Some(total_matches) = app.global_search.total_matches {
            t!(
                "search.results_count",
                shown = shown_count,
                total = total_matches
            )
            .to_string()
        } else {
            t!("search.results_count_partial", shown = shown_count).to_string()
        };
        ui.label(
            egui::RichText::new(header_text)
                .size(11.0)
                .color(egui::Color32::from_gray(120)),
        );
    });

    ui.add_space(4.0);

    // --- MANUAL VIRTUALIZATION (same approach as list view) ---
    let total_rows = filtered_indices.len();
    let total_content_height = total_rows as f32 * RESULT_ROW_HEIGHT;
    let viewport_h = results_height;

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
                .and_then(|sel| actions::filtered_position(&filtered_indices, sel));

            let page_step = ((viewport_h / RESULT_ROW_HEIGHT).floor() as usize).max(1);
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

            app.global_search
                .select_single_result(filtered_indices[new_filtered_pos]);

            // Auto-scroll to keep selected item visible.
            let item_top = new_filtered_pos as f32 * RESULT_ROW_HEIGHT;
            let item_bottom = item_top + RESULT_ROW_HEIGHT;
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
    let panel_size = egui::vec2(ui.available_width(), panel_height);
    let (panel_rect, _) = ui.allocate_exact_size(panel_size, egui::Sense::hover());
    let viewport_rect = egui::Rect::from_min_max(
        panel_rect.min,
        egui::pos2(panel_rect.max.x, panel_rect.max.y - footer_height),
    );

    // Reserve space for the scrollbar so rows don't extend underneath it.
    let has_scrollbar = total_content_height > viewport_h;
    let available_w = if has_scrollbar {
        viewport_rect.width() - SCROLLBAR_WIDTH - SCROLLBAR_GAP - 2.0
    } else {
        viewport_rect.width()
    };

    // Mouse wheel scroll (same x5 multiplier as list view).
    let pointer_over = ui
        .ctx()
        .pointer_hover_pos()
        .is_some_and(|pos| viewport_rect.contains(pos));
    if pointer_over && app.global_search.rename_state.is_none() {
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
        .and_then(|rename| actions::filtered_position(&filtered_indices, rename.source_index))
    {
        let item_top = rename_position as f32 * RESULT_ROW_HEIGHT;
        let item_bottom = item_top + RESULT_ROW_HEIGHT;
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
    let vis_min_row =
        ((current_scroll / RESULT_ROW_HEIGHT).floor() as usize).saturating_sub(overscan);
    let vis_max_row =
        (((current_scroll + viewport_h) / RESULT_ROW_HEIGHT).ceil() as usize) + overscan;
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
    let mut icon_request_budget = if is_scrolling { 2usize } else { 6usize };
    let open_folder_label = t!("search.open_folder").to_string();
    let open_file_label = t!("search.open_file").to_string();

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
        let Some(&source_idx) = filtered_indices.get(i) else {
            continue;
        };

        let item_rect = egui::Rect::from_min_size(
            egui::pos2(
                content_min.x,
                content_min.y + (i as f32 * RESULT_ROW_HEIGHT) - current_scroll,
            ),
            egui::vec2(available_w, RESULT_ROW_HEIGHT),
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
            &open_folder_label,
            &open_file_label,
            &mut activate_result,
        );
    }

    // Custom scrollbar (same as list view).
    if total_content_height > viewport_h
        && max_scroll > 0.0
        && app.global_search.rename_state.is_none()
    {
        scrollbar::render_scrollbar(
            ui,
            viewport_rect,
            viewport_h,
            total_content_height,
            max_scroll,
            current_scroll,
            &mut app.global_search.scroll_offset_y,
        );
    }

    // Real pagination: request next page using offset/limit.
    if !app.global_search.query.is_empty() {
        if shows_load_more {
            let current_loaded = app.global_search.service_results_loaded;
            let next_offset = current_loaded;
            let next_limit = LOAD_MORE_STEP.min(MAX_SEARCH_RESULTS.saturating_sub(current_loaded));

            let footer_rect = egui::Rect::from_min_max(
                egui::pos2(panel_rect.min.x, panel_rect.max.y - footer_height),
                panel_rect.max,
            );
            let mut footer_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(footer_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            footer_ui.add_space(6.0);
            footer_ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(
                        t!("search.results_loaded", count = current_loaded).to_string(),
                    )
                    .size(10.0)
                    .color(egui::Color32::from_gray(120)),
                );
                if ui
                    .button(t!("search.load_more", count = next_limit).to_string())
                    .on_hover_text(t!("search.load_more_hint"))
                    .clicked()
                {
                    queue_load_more(app, next_offset, next_limit);
                }
            });
        } else if shows_max_reached {
            let footer_rect = egui::Rect::from_min_max(
                egui::pos2(panel_rect.min.x, panel_rect.max.y - footer_height),
                panel_rect.max,
            );
            let mut footer_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(footer_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            footer_ui.add_space(6.0);
            footer_ui.label(
                egui::RichText::new(
                    t!("search.max_reached", count = MAX_SEARCH_RESULTS).to_string(),
                )
                .size(10.0)
                .color(egui::Color32::from_gray(120)),
            );
        }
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
        && !filtered_indices.is_empty()
    {
        let selected_idx = app
            .global_search
            .selected_index
            .filter(|idx| actions::filtered_contains(&filtered_indices, *idx))
            .unwrap_or(filtered_indices[0]);
        app.global_search.select_single_result(selected_idx);

        if let Some(full_path) = app
            .global_search
            .results
            .get(selected_idx)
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
        && !filtered_indices.is_empty()
    {
        let selected_idx = app
            .global_search
            .selected_index
            .filter(|idx| actions::filtered_contains(&filtered_indices, *idx))
            .unwrap_or(filtered_indices[0]);
        app.global_search.select_single_result(selected_idx);

        if let Some((full_path, is_dir)) = app
            .global_search
            .results
            .get(selected_idx)
            .map(|r| (r.full_path.clone(), r.is_dir))
        {
            activate_result = Some(ResultAction::OpenFolder(full_path, is_dir));
        }
    }

    // Restore the taken Vec so the cache is valid for the next frame.
    app.global_search.cached_sorted_indices = filtered_indices;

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

fn queue_load_more(app: &mut ImageViewerApp, next_offset: u32, next_limit: u32) {
    if app.global_search.pending_query_dispatch_at.is_some() {
        return;
    }
    let Some(page) = app.global_search.next_page.take() else {
        return;
    };
    app.global_search.loading = true;
    app.global_search.in_flight_query = Some(app.global_search.query.clone());
    app.global_search.in_flight_started_at = Some(std::time::Instant::now());
    app.global_search.requested_offset = next_offset;
    app.global_search.requested_limit = next_limit;

    if let Err(std::sync::mpsc::SendError(
        crate::workers::global_search_worker::GlobalSearchRequest::Search { page, .. },
    )) = app.global_search.sender.send(
        crate::workers::global_search_worker::GlobalSearchRequest::Search {
            query: app.global_search.query.clone(),
            mode: app.global_search.search_mode,
            source: app
                .global_search
                .result_source
                .unwrap_or_else(|| app.global_search.engine.into()),
            offset: next_offset,
            page: Some(page),
            limit: next_limit,
            filter: app.global_search.dispatched_filter,
            everything_tags: app.global_search.everything_tags.clone(),
            trace: None,
            cancellation: app.global_search.search_cancellation.clone(),
        },
    ) {
        app.global_search.next_page = page;
        app.global_search.loading = false;
        app.global_search.in_flight_query = None;
        app.global_search.in_flight_started_at = None;
        log::error!("[GLOBAL-SEARCH] Failed to queue load-more request: worker disconnected");
    }
}

fn ensure_tagged_results_for_active_filter(app: &mut ImageViewerApp) {
    let pattern = SearchPattern {
        text: &app.global_search.query,
        mode: app.global_search.search_mode,
    };
    if pattern.is_empty() || !app.global_search.allows_tagged_supplement() {
        clear_tagged_results(app);
        return;
    }
    if pattern.mode == SearchMode::Regex && app.global_search.pending_query_dispatch_at.is_some() {
        return;
    }

    let tag_filter = app.expanded_global_tag_filter();
    if !tag_filter_is_active(&tag_filter) {
        clear_tagged_results(app);
        return;
    }

    let cache_key =
        TaggedResultsCacheKey::new(&app.global_search, tag_filter, app.tag_assignments_epoch);
    if app.global_search.tagged_results_cache_key.as_ref() == Some(&cache_key) {
        return;
    }
    if app
        .global_search
        .tagged_results_inflight
        .as_ref()
        .is_some_and(|(_, inflight_key)| inflight_key == &cache_key)
    {
        return;
    }

    app.global_search.cancel_tagged_results_request();

    let service_len = app
        .global_search
        .service_results_prefix_len
        .min(app.global_search.results.len());
    let excluded_paths = app.global_search.results[..service_len]
        .iter()
        .map(|result| normalize_search_path_key(&result.full_path))
        .collect::<HashSet<_>>();
    let request_id = app.global_search.next_tagged_results_request_id();
    let request = TaggedResultsRequest {
        request_id,
        cache_key: cache_key.clone(),
        tag_assignments: app.tag_assignments.clone(),
        excluded_paths,
        limit: TAGGED_RESULTS_INJECTION_LIMIT,
    };
    app.global_search.tagged_results_inflight = Some((request_id, cache_key.clone()));
    if let Err(error) = app.global_search.tagged_results_sender.send(request) {
        app.global_search.tagged_results_inflight = None;
        app.global_search.tagged_results_cache_key = Some(cache_key);
        log::error!("[GlobalSearch] Failed to queue tagged results: {error}");
    }
}

fn clear_tagged_results(app: &mut ImageViewerApp) {
    if app.global_search.tagged_results_cache_key.is_none()
        && app.global_search.tagged_results_inflight.is_none()
        && app.global_search.results.len() <= app.global_search.service_results_prefix_len
    {
        return;
    }

    app.global_search.cancel_tagged_results_request();
    if app.global_search.truncate_tagged_results() {
        mark_tagged_results_changed(app);
    }
}

fn mark_tagged_results_changed(app: &mut ImageViewerApp) {
    app.global_search.cached_filtered_indices.clear();
    app.global_search.cached_sorted_indices.clear();
    app.global_search.results_generation = app.global_search.results_generation.wrapping_add(1);
}

fn tag_filter_is_active(tag_filter: &GlobalSearchTagFilter) -> bool {
    match tag_filter {
        GlobalSearchTagFilter::All => false,
        GlobalSearchTagFilter::Any => true,
        GlobalSearchTagFilter::Selected(ids) => !ids.is_empty(),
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
