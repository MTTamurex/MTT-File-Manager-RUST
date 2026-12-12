//! Tagged files whose names match the query are added after the engine's
//! results while a tag filter is active, so tagged items outside the index
//! still appear.

use crate::app::global_search_state::GlobalSearchTagFilter;
use crate::app::state::ImageViewerApp;
use crate::workers::tagged_results_worker::{
    normalize_search_path_key, TaggedResultsCacheKey, TaggedResultsRequest,
};
use mtt_search_protocol::search_pattern::{SearchMode, SearchPattern};
use std::collections::HashSet;

const TAGGED_RESULTS_INJECTION_LIMIT: usize = 2_000;

pub(super) fn ensure_for_active_filter(app: &mut ImageViewerApp) {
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
