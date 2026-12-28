use std::time::{Duration, Instant};

use eframe::egui;
use mtt_search_protocol::name_query::NameQuery;
use mtt_search_protocol::search_pattern::SearchMode;

use super::INITIAL_PAGE_LIMIT;
use crate::app::global_search_state::{GlobalSearchState, GlobalSearchTagFilter, RegexSearchError};
use crate::app::state::ImageViewerApp;
use crate::infrastructure::everything_search::TagFilter;
use crate::workers::global_search_worker::{
    FirstPageTrace, GlobalSearchRequest, SearchEngine, SearchSource,
};

/// Dispatched on the frame of the edit: each keystroke cancels the previous
/// search end to end, so waiting for typing to pause would only add latency.
pub(super) fn schedule_typed_query(search: &mut GlobalSearchState, typed_at: Instant) {
    search.invalidate_search();
    search.regex_error = None;
    let keep_previous_results = search.engine == SearchEngine::Everything
        && search.result_source == Some(SearchSource::Everything)
        && !search.results.is_empty()
        && !search.query.is_empty();
    if keep_previous_results {
        // Keep the completed list intact until the replacement is ready.
        search.next_page = None;
        search.total_matches = None;
    } else if search.engine == SearchEngine::Mtt && search.search_mode == SearchMode::Text {
        let matcher = NameQuery::new(&search.query);
        search.retain_results_matching(&matcher);
    } else {
        let loading_since = if search.results.is_empty() {
            search.empty_results_loading_since
        } else {
            None
        };
        search.clear_transient_results();
        search.empty_results_loading_since = loading_since;
    }
    if search.results.is_empty() {
        search.result_source = None;
    }
    search.loading = true;
    search.requested_offset = 0;
    search.requested_limit = INITIAL_PAGE_LIMIT;
    if !keep_previous_results {
        search.scroll_offset_y = 0.0;
        search.last_scroll_offset_y = 0.0;
    }
    search.in_flight_query = None;
    search.in_flight_started_at = None;
    search.pending_query_typed_at = Some(typed_at);
    search.pending_query_dispatch_at = Some(typed_at);
}

/// A changed query or search mode. A change of mode is a new query even if
/// the text is unchanged.
pub(super) fn query_edited(search: &mut GlobalSearchState) {
    if search.query.is_empty() {
        search.invalidate_search();
    } else {
        schedule_typed_query(search, Instant::now());
    }
}

/// With no query there is nothing to show: drop results that arrive anyway.
/// The advanced filters stay as they are; only Reset filters clears them.
pub(super) fn clear_while_empty(search: &mut GlobalSearchState) {
    if !search.query.is_empty() {
        return;
    }
    if search.everything_view.is_active() {
        search.everything_view.stop();
    }
    search.regex_error = None;
    search.result_source = None;
    search.release_transient_results();
    search.clear_transient_caches();
    search.loading = false;
    search.requested_offset = 0;
    search.requested_limit = INITIAL_PAGE_LIMIT;
    search.pending_query_dispatch_at = None;
    search.pending_query_typed_at = None;
    search.first_page_to_render = None;
    search.scroll_offset_y = 0.0;
    search.last_scroll_offset_y = 0.0;
    search.in_flight_query = None;
    search.in_flight_started_at = None;
}

pub(super) fn sync_everything_tags(app: &mut ImageViewerApp) {
    let selection = if app.global_search.engine == SearchEngine::Everything
        && !app.global_search.query.is_empty()
        && app.global_search.tag_filter != GlobalSearchTagFilter::All
    {
        app.expanded_global_tag_filter()
    } else {
        GlobalSearchTagFilter::All
    };
    let search = &mut app.global_search;
    let changed = match &search.everything_tags {
        Some(tags) => tags.selection != selection || tags.epoch != app.tag_assignments_epoch,
        None => selection != GlobalSearchTagFilter::All,
    };
    if !changed {
        return;
    }
    search.everything_tags = (selection != GlobalSearchTagFilter::All).then(|| TagFilter {
        selection,
        assignments: app.tag_assignments_normalized.clone(),
        epoch: app.tag_assignments_epoch,
        paths: app.tag_assignments.clone(),
    });
    if search.engine == SearchEngine::Everything
        && !search.query.is_empty()
        && search.pending_query_dispatch_at.is_none()
    {
        search.invalidate_search();
        search.clear_transient_results();
        search.result_source = None;
        search.regex_error = None;
        search.next_page = None;
        search.loading = true;
        search.pending_query_dispatch_at = Some(Instant::now());
    }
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
/// the engine filters before paging. MTT keeps the old rows while waiting;
/// Everything replaces the list with the complete filtered set.
pub(super) fn refilter_if_changed(search: &mut GlobalSearchState, ctx: &egui::Context) {
    if search.query.is_empty()
        || matches!(
            search.regex_error,
            Some(RegexSearchError::InvalidPattern | RegexSearchError::UnsupportedService)
        )
        || search.pending_query_dispatch_at.is_some()
        || search.service_filter() == search.dispatched_filter
    {
        return;
    }
    search.invalidate_search();
    if search.drive_filter != search.dispatched_filter.drives {
        search.scroll_offset_y = 0.0;
        search.last_scroll_offset_y = 0.0;
    }
    if search.engine == SearchEngine::Everything {
        search.clear_transient_results();
        search.result_source = None;
    } else if search.search_mode == SearchMode::Regex {
        search.cancel_tagged_results_request();
    }
    search.regex_error = None;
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
        || search.regex_error.is_some()
        || search.rename_state.is_some()
        || !deadline_reached(ctx, deadline, Instant::now())
    {
        return;
    }

    search.clear_result_selection();
    if super::everything_list::try_start(search, ctx) {
        return;
    }
    let source = search.engine.into();
    dispatch_loaded(search, source);
}

pub(super) fn dispatch_loaded(search: &mut GlobalSearchState, source: SearchSource) {
    if source == SearchSource::Everything
        && search.uses_everything_regex()
        && matches!(search.result_source, Some(SearchSource::MttFallback(_)))
    {
        search.clear_transient_results();
        search.result_source = None;
    }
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
        mode: search.search_mode,
        source,
        offset: search.requested_offset,
        page: None,
        limit: search.requested_limit,
        filter: search.dispatched_filter,
        everything_tags: search.everything_tags.clone(),
        trace,
        cancellation: search.search_cancellation.clone(),
    }) {
        if search.refreshing_everything_results() {
            search.clear_transient_results();
        }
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
    fn everything_edits_keep_the_completed_list_until_the_replacement_arrives() {
        let (sender, requests) = std::sync::mpsc::channel();
        let (_, responses) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, responses);
        search.engine = SearchEngine::Everything;
        // App tags keep Everything on the loaded list, filtered by the app.
        search.tag_filter = GlobalSearchTagFilter::Any;
        search.query = "different".into();
        search.result_source = Some(SearchSource::Everything);
        search.scroll_offset_y = 120.0;
        search.results.push(mtt_search_protocol::SearchResultItem {
            name: "report.txt".into(),
            full_path: r"C:\Data\report.txt".into(),
            is_dir: false,
            size: 0,
        });
        let previous = search.search_cancellation.clone();

        schedule_typed_query(&mut search, Instant::now());
        dispatch_if_due(&mut search, &egui::Context::default());

        assert!(previous.is_cancelled());
        assert!(search.refreshing_everything_results());
        assert_eq!(search.results[0].name, "report.txt");
        assert_eq!(search.scroll_offset_y, 120.0);
        assert!(matches!(
            requests.try_recv().unwrap(),
            GlobalSearchRequest::Search { query, offset: 0, page: None, .. }
                if query == "different"
        ));

        search.time_out_search();
        assert!(search.results.is_empty());
        assert!(!search.refreshing_everything_results());
    }

    #[test]
    fn everything_alone_serves_a_search_as_a_virtual_list() {
        let (sender, requests) = std::sync::mpsc::channel();
        let (_, responses) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, responses);
        search.engine = SearchEngine::Everything;
        search.query = "gi".into();

        schedule_typed_query(&mut search, Instant::now());
        dispatch_if_due(&mut search, &egui::Context::default());

        assert!(search.everything_view.is_active());
        assert_eq!(search.result_source, Some(SearchSource::Everything));
        assert!(search.loading);
        // The paged engine worker is not involved.
        assert!(requests.try_recv().is_err());

        search.engine = SearchEngine::Mtt;
        schedule_typed_query(&mut search, Instant::now());
        dispatch_if_due(&mut search, &egui::Context::default());
        assert!(!search.everything_view.is_active());
        assert!(requests.try_recv().is_ok());
    }

    #[test]
    fn changing_regex_filters_cancels_tagged_work_before_dispatching_the_replacement() {
        use crate::app::global_search_state::GlobalSearchTagFilter;
        use crate::workers::tagged_results_worker::TaggedResultsCacheKey;

        let (sender, requests) = std::sync::mpsc::channel();
        let (_, responses) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, responses);
        let ctx = egui::Context::default();
        search.query = r"\.txt$".into();
        search.search_mode = SearchMode::Regex;
        let old_key = TaggedResultsCacheKey::new(&search, GlobalSearchTagFilter::Any, 0);
        let old_request = search.next_tagged_results_request_id();
        search.tagged_results_inflight = Some((old_request, old_key.clone()));

        search.drive_filter = 'D'.into();
        refilter_if_changed(&mut search, &ctx);

        let new_key = TaggedResultsCacheKey::new(&search, GlobalSearchTagFilter::Any, 0);
        assert_ne!(old_key, new_key);
        assert!(search.tagged_results_inflight.is_none());
        assert_ne!(
            search
                .tagged_results_active_request_id
                .load(std::sync::atomic::Ordering::Relaxed),
            old_request,
        );

        dispatch_if_due(&mut search, &ctx);
        assert!(matches!(
            requests.try_recv().unwrap(),
            GlobalSearchRequest::Search { filter, mode: SearchMode::Regex, .. }
                if filter.drives.letters() == ['D']
        ));
    }

    #[test]
    fn switching_modes_reschedules_the_same_text_and_cancels_the_previous_query() {
        let (sender, requests) = std::sync::mpsc::channel();
        let (_, responses) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, responses);
        let ctx = egui::Context::default();
        search.query = r"\.mp4$".into();

        schedule_typed_query(&mut search, Instant::now());
        dispatch_if_due(&mut search, &ctx);
        let GlobalSearchRequest::Search {
            mode: SearchMode::Text,
            cancellation,
            ..
        } = requests.try_recv().unwrap()
        else {
            panic!("expected a text search");
        };

        search.search_mode = SearchMode::Regex;
        schedule_typed_query(&mut search, Instant::now());
        dispatch_if_due(&mut search, &ctx);
        assert!(cancellation.is_cancelled());
        assert!(matches!(
            requests.try_recv().unwrap(),
            GlobalSearchRequest::Search { query, mode: SearchMode::Regex, page: None, .. }
                if query == r"\.mp4$"
        ));
    }

    #[test]
    fn regex_edits_dispatch_without_using_previous_rows_or_resetting_an_empty_loading_timer() {
        let (sender, requests) = std::sync::mpsc::channel();
        let (_, responses) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, responses);
        let previous = search.search_cancellation.clone();
        search.search_mode = SearchMode::Regex;
        search.query = "[".into();
        let now = Instant::now();
        search.empty_results_loading_since = Some(now);

        schedule_typed_query(&mut search, now);
        dispatch_if_due(&mut search, &egui::Context::default());
        assert!(previous.is_cancelled());
        assert!(search.results.is_empty());
        assert_eq!(search.empty_results_loading_since, Some(now));
        assert!(matches!(
            requests.try_recv().unwrap(),
            GlobalSearchRequest::Search { query, mode: SearchMode::Regex, .. } if query == "["
        ));
    }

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
