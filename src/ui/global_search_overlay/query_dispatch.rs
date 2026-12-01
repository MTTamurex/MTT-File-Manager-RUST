use std::time::{Duration, Instant};

use eframe::egui;

use super::INITIAL_PAGE_LIMIT;
use crate::app::global_search_state::GlobalSearchState;
use crate::workers::global_search_worker::{FirstPageTrace, GlobalSearchRequest};

/// Dispatched on the frame of the edit: each keystroke cancels the previous
/// search end to end, so waiting for typing to pause would only add latency.
pub(super) fn schedule_typed_query(search: &mut GlobalSearchState, typed_at: Instant) {
    // Keep matching rows (and their cached metadata and thumbnails) so the
    // list does not blink between "searching" and results while typing.
    let query = search.query.clone();
    search.retain_results_matching(&query);
    search.loading = true;
    search.requested_offset = 0;
    search.requested_limit = INITIAL_PAGE_LIMIT;
    search.scroll_offset_y = 0.0;
    search.last_scroll_offset_y = 0.0;
    search.in_flight_query = None;
    search.in_flight_started_at = None;
    search.pending_query_typed_at = Some(typed_at);
    search.pending_query_dispatch_at = Some(typed_at);
}

pub(super) fn deadline_reached(ctx: &egui::Context, deadline: Instant, now: Instant) -> bool {
    if now >= deadline {
        return true;
    }

    // egui subtracts its predicted frame time from delayed repaint requests.
    // Target the real deadline and re-arm on any frame that still arrives early.
    let predicted_frame = ctx
        .input(|input| Duration::try_from_secs_f32(input.predicted_dt).unwrap_or(Duration::ZERO));
    ctx.request_repaint_after((deadline - now).saturating_add(predicted_frame));
    false
}

/// A changed category, drive or size filter runs the query again with it:
/// the service filters before paging, so the new pages only hold matches of
/// the filter. The rows on screen stay (the app hides those the filter
/// excludes) until the first filtered page replaces them.
pub(super) fn refilter_if_changed(search: &mut GlobalSearchState, ctx: &egui::Context) {
    if search.query.is_empty()
        || search.pending_query_dispatch_at.is_some()
        || search.service_filter() == search.dispatched_filter
    {
        return;
    }
    search.invalidate_search();
    search.next_page = None;
    search.total_matches = None;
    search.loading = true;
    search.pending_query_dispatch_at = Some(Instant::now());
    ctx.request_repaint();
}

pub(super) fn dispatch_if_due(search: &mut GlobalSearchState, ctx: &egui::Context) {
    let Some(deadline) = search.pending_query_dispatch_at else {
        return;
    };
    if search.query.is_empty()
        || search.rename_state.is_some()
        || !deadline_reached(ctx, deadline, Instant::now())
    {
        return;
    }

    search.clear_result_selection();
    search.loading = true;
    search.requested_offset = 0;
    search.requested_limit = INITIAL_PAGE_LIMIT;
    search.pending_query_dispatch_at = None;

    let dispatched_at = Instant::now();
    search.in_flight_query = Some(search.query.clone());
    search.in_flight_started_at = Some(dispatched_at);
    let trace = search
        .pending_query_typed_at
        .take()
        .and_then(|typed_at| FirstPageTrace::begin(typed_at, dispatched_at));

    search.dispatched_filter = search.service_filter();
    if let Err(error) = search.sender.send(GlobalSearchRequest::Search {
        query: search.query.clone(),
        offset: search.requested_offset,
        page: None,
        limit: search.requested_limit,
        filter: search.dispatched_filter,
        trace,
        cancellation: search.search_cancellation.clone(),
    }) {
        search.loading = false;
        search.in_flight_query = None;
        search.in_flight_started_at = None;
        log::error!("[GLOBAL-SEARCH] Failed to queue search request: {}", error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_early_frame_rearms_the_debounce_at_the_actual_deadline() {
        let ctx = egui::Context::default();
        let now = Instant::now();
        let remaining = Duration::from_millis(5);
        let deadline = now + remaining;
        let observed_delay = std::sync::Arc::new(std::sync::Mutex::new(None));
        let callback_delay = observed_delay.clone();
        ctx.set_request_repaint_callback(move |info| {
            *callback_delay.lock().unwrap() = Some(info.delay);
        });

        assert!(!deadline_reached(&ctx, deadline, now));
        assert_eq!(*observed_delay.lock().unwrap(), Some(remaining));
        assert!(deadline_reached(&ctx, deadline, deadline));
    }

    #[test]
    fn dispatching_a_new_term_cannot_reuse_the_previous_page() {
        let (sender, requests) = std::sync::mpsc::channel();
        let (_, responses) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, responses);
        search.query = "previous".into();
        search.results.push(mtt_search_protocol::SearchResultItem {
            name: "previous.txt".into(),
            full_path: r"C:\Data\previous.txt".into(),
            is_dir: false,
            size: 0,
        });
        search.query = "next".into();
        search.empty_results_loading_since = Some(Instant::now());
        schedule_typed_query(&mut search, Instant::now());
        assert!(search.results.is_empty());
        assert!(search.empty_results_loading_since.is_none());
        search.pending_query_dispatch_at = Some(Instant::now());

        dispatch_if_due(&mut search, &egui::Context::default());

        assert!(matches!(
            requests.try_recv().unwrap(),
            GlobalSearchRequest::Search { query, offset: 0, .. } if query == "next"
        ));
        assert!(search.loading);
        assert!(search.results.is_empty());
    }
}
