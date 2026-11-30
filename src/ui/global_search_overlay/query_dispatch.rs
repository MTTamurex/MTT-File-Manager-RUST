use std::time::{Duration, Instant};

use eframe::egui;

use super::INITIAL_PAGE_LIMIT;
use crate::app::global_search_state::GlobalSearchState;
use crate::workers::global_search_worker::{FirstPageTrace, GlobalSearchRequest};

fn deadline_reached(ctx: &egui::Context, deadline: Instant, now: Instant) -> bool {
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
    search.results.clear();
    search.results_generation += 1;
    search.service_results_loaded = 0;
    search.service_results_prefix_len = 0;
    search.cancel_tagged_results_request();
    search.has_more_results = false;
    search.total_matches = None;
    search.requested_offset = 0;
    search.requested_limit = INITIAL_PAGE_LIMIT;
    search.scroll_offset_y = 0.0;
    search.last_scroll_offset_y = 0.0;
    search.pending_query_dispatch_at = None;

    let dispatched_at = Instant::now();
    search.in_flight_query = Some(search.query.clone());
    search.in_flight_started_at = Some(dispatched_at);
    let trace = search
        .pending_query_typed_at
        .take()
        .and_then(|typed_at| FirstPageTrace::begin(typed_at, dispatched_at));

    if let Err(error) = search.sender.send(GlobalSearchRequest::Search {
        query: search.query.clone(),
        offset: search.requested_offset,
        limit: search.requested_limit,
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
}
