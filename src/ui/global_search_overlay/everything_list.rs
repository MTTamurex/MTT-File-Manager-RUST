//! When the Everything engine serves a search by itself, the result list is
//! virtual: Everything answers with the full count and each screen of rows
//! is read on demand, in Everything's own order and syntax. Searches it
//! cannot answer alone (app tags, a regex with filters) use the loaded list.

use std::time::Instant;

use eframe::egui;
use mtt_search_protocol::search_pattern::SearchMode;

use crate::app::global_search_state::everything_view::ViewEvent;
use crate::app::global_search_state::{
    GlobalSearchSortMode, GlobalSearchState, GlobalSearchTagFilter,
};
use crate::infrastructure::everything_search::protocol::Sort;
use crate::infrastructure::everything_search::window::WindowQuery;
use crate::infrastructure::everything_search::Interrupted;
use crate::workers::global_search_worker::{FirstPageTrace, SearchEngine, SearchSource};

fn sort(search: &GlobalSearchState) -> Sort {
    match (search.sort_mode, search.sort_descending) {
        // Everything's own order stands in for relevance.
        (GlobalSearchSortMode::Relevance, _) | (GlobalSearchSortMode::Name, false) => {
            Sort::NameAscending
        }
        (GlobalSearchSortMode::Name, true) => Sort::NameDescending,
        (GlobalSearchSortMode::ModifiedDate, false) => Sort::ModifiedAscending,
        (GlobalSearchSortMode::ModifiedDate, true) => Sort::ModifiedDescending,
    }
}

/// The Everything query for the current search, when Everything can serve
/// it without the app filtering its results.
fn window_query(search: &GlobalSearchState) -> Option<WindowQuery> {
    if search.engine != SearchEngine::Everything
        || search.query.is_empty()
        || search.tag_filter != GlobalSearchTagFilter::All
    {
        return None;
    }
    let filter = search.service_filter();
    let query = WindowQuery {
        text: search.query.clone(),
        mode: search.search_mode,
        filter: filter.resolve(),
        created: filter.created,
        sort: sort(search),
    };
    query.search_text().is_some().then_some(query)
}

/// Starts the virtual list for a due search. Returns false when the loaded
/// list must serve it instead; the virtual list is then stopped.
pub(super) fn try_start(search: &mut GlobalSearchState, ctx: &egui::Context) -> bool {
    let Some(query) = window_query(search) else {
        search.everything_view.stop();
        return false;
    };
    let dispatched_at = Instant::now();
    let trace = search
        .pending_query_typed_at
        .and_then(|typed_at| FirstPageTrace::begin(typed_at, dispatched_at));
    if !search.everything_view.start(query, ctx, trace) {
        return false;
    }
    search.pending_query_dispatch_at = None;
    search.pending_query_typed_at = None;
    search.first_page_to_render = None;
    search.release_transient_results();
    search.regex_error = None;
    search.next_page = None;
    search.total_matches = None;
    search.dispatched_filter = search.service_filter();
    search.result_source = Some(SearchSource::Everything);
    mark_started(search, dispatched_at);
    true
}

fn mark_started(search: &mut GlobalSearchState, dispatched_at: Instant) {
    search.loading = true;
    search.in_flight_query = Some(search.query.clone());
    search.in_flight_started_at = Some(dispatched_at);
}

/// A new sort order reads the list again in that order.
pub(super) fn follow_sort(search: &mut GlobalSearchState, ctx: &egui::Context) {
    let wanted = sort(search);
    let Some(query) = search
        .everything_view
        .query()
        .filter(|query| query.sort != wanted)
        .cloned()
    else {
        return;
    };
    search.clear_result_selection();
    search.scroll_offset_y = 0.0;
    let dispatched_at = Instant::now();
    let started = search.everything_view.start(
        WindowQuery {
            sort: wanted,
            ..query
        },
        ctx,
        None,
    );
    if started {
        mark_started(search, dispatched_at);
    } else {
        super::query_dispatch::dispatch_loaded(search, SearchSource::Everything);
    }
}

/// Applies the pages Everything sent since the last frame.
pub(super) fn poll(search: &mut GlobalSearchState) {
    // A delayed filesystem refresh can be rescheduled repeatedly. Keep
    // showing pages of the current query while that refresh is pending.
    if search.pending_query_dispatch_at.is_some()
        && (search.pending_query_typed_at.is_some()
            || !search.everything_view.is_active()
            || search.everything_view.query() != window_query(search).as_ref())
    {
        return;
    }
    for event in search.everything_view.poll() {
        apply_event(search, event);
    }
}

fn apply_event(search: &mut GlobalSearchState, event: ViewEvent) {
    match event {
        ViewEvent::Answered { total, trace } => {
            if let Some(trace) = trace {
                trace.stage("page_applied");
                search.first_page_to_render = Some(trace);
            }
            search.loading = false;
            search.in_flight_query = None;
            search.in_flight_started_at = None;
            search.last_search_progress_at = Some(Instant::now());
            search.total_matches = Some(u64::from(total));
        }
        ViewEvent::Failed(Interrupted::Unavailable(reason)) => {
            search.everything_view.stop();
            let source = SearchSource::MttFallback(reason);
            search.result_source = Some(source);
            super::query_dispatch::dispatch_loaded(search, source);
        }
        ViewEvent::WorkerStopped => {
            super::query_dispatch::dispatch_loaded(search, SearchSource::Everything);
        }
        ViewEvent::Failed(_) => {}
    }
}

/// Keeps the selected rows while their pages leave the cache, and reads
/// the pages of selected rows not loaded yet (a range selected across
/// rows never scrolled through).
pub(super) fn pin_selection(search: &mut GlobalSearchState, ctx: &egui::Context) {
    if search.everything_view.is_active() {
        let selected = search.selected_indices.iter().copied().collect::<Vec<_>>();
        search
            .everything_view
            .request_indices(selected.iter().copied(), ctx);
        search.everything_view.pin(selected);
    }
}

/// Whether highlighting can show why Everything matched a name: only for
/// plain words, where its rule is a case-insensitive substring like MTT's.
pub(super) fn plain_words(search: &GlobalSearchState) -> bool {
    search.search_mode == SearchMode::Text
        && search
            .query
            .chars()
            .all(|c| c.is_alphanumeric() || c.is_whitespace() || matches!(c, '.' | '_' | '-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search(query: &str) -> GlobalSearchState {
        let (sender, _) = std::sync::mpsc::channel();
        let (_, receiver) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.engine = SearchEngine::Everything;
        search.query = query.into();
        search
    }

    #[test]
    #[ignore = "requires a running Everything instance with matches for all four queries"]
    fn live_everything_delivers_the_last_typed_query_on_repaint() {
        use super::super::query_dispatch::{dispatch_if_due, schedule_typed_query};
        use std::time::Duration;

        let ctx = egui::Context::default();
        let (wake, repaint) = std::sync::mpsc::channel();
        ctx.set_request_repaint_callback(move |_| {
            let _ = wake.send(());
        });
        let mut search = search("");
        let mut samples = Vec::new();
        for text in ["ext:txt", "ext:pdf", "report", "file"]
            .into_iter()
            .cycle()
            .take(24)
        {
            for end in 1..text.len() {
                search.query = text[..end].to_owned();
                schedule_typed_query(&mut search, Instant::now());
                dispatch_if_due(&mut search, &ctx);
                std::thread::sleep(Duration::from_millis(20));
            }
            search.query = text.to_owned();
            let start = Instant::now();
            schedule_typed_query(&mut search, start);
            dispatch_if_due(&mut search, &ctx);
            let deadline = start + Duration::from_secs(4);
            while search.loading {
                let remaining = deadline.checked_duration_since(Instant::now()).unwrap();
                repaint.recv_timeout(remaining).expect("missing repaint");
                let _ = ctx.run_ui(Default::default(), |_| poll(&mut search));
            }
            samples.push((text, start.elapsed().as_millis()));
            assert_eq!(search.result_source, Some(SearchSource::Everything));
            assert!(search.result_count() > 0);
            for index in 0..search.result_count().min(200) {
                let item = search.result(index).unwrap();
                if let Some(extension) = text.strip_prefix("ext:") {
                    assert!(std::path::Path::new(&item.name)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension)));
                } else {
                    assert!(item.name.to_ascii_lowercase().contains(text));
                }
            }
        }
        eprintln!("Last edit to first page (ms): {samples:?}");
    }

    #[test]
    fn everything_serves_plain_and_filtered_searches_alone() {
        let mut search = search("gi");
        assert_eq!(window_query(&search).unwrap().text, "gi");
        search.drive_filter = 'C'.into();
        search.drive_filter.set('E', true);
        assert_eq!(
            window_query(&search).unwrap().search_text().as_deref(),
            Some("<gi> <C:|E:>")
        );
        search.min_size_mb = Some(1);
        assert!(window_query(&search).is_some());
    }

    #[test]
    fn app_tags_mtt_and_regex_with_filters_use_the_loaded_list() {
        let mut search = search("gi");
        search.tag_filter = GlobalSearchTagFilter::Any;
        assert!(window_query(&search).is_none());
        let mut search = super::tests::search("gi");
        search.engine = SearchEngine::Mtt;
        assert!(window_query(&search).is_none());
        let mut search = super::tests::search("^a");
        search.search_mode = SearchMode::Regex;
        assert!(window_query(&search).is_some());
        search.drive_filter = 'C'.into();
        assert!(window_query(&search).is_none());
    }

    #[test]
    fn a_scheduled_refresh_allows_ready_pages_only_for_the_current_query() {
        use crate::app::global_search_state::everything_view::EverythingView;
        use crate::infrastructure::everything_search::window::Window;
        use crate::workers::everything_window_worker::{WindowClient, WindowResponse};

        let mut search = search("report");
        let (client, requests, responses) = WindowClient::test_channels();
        search.everything_view = EverythingView::with_test_client(client);
        assert!(try_start(&mut search, &egui::Context::default()));
        let request = requests.try_recv().unwrap();
        let deadline = Instant::now() + std::time::Duration::from_millis(500);
        search.pending_query_dispatch_at = Some(deadline);
        responses
            .send(WindowResponse {
                generation: request.generation,
                page: request.page,
                result: Ok(Window {
                    total: 0,
                    rows: vec![],
                }),
                trace: None,
            })
            .unwrap();

        search.drive_filter = 'D'.into();
        poll(&mut search);
        assert!(search.loading);
        assert_eq!(search.total_matches, None);

        search.drive_filter = Default::default();
        poll(&mut search);
        assert!(!search.loading);
        assert_eq!(search.total_matches, Some(0));
        assert_eq!(search.pending_query_dispatch_at, Some(deadline));
    }

    #[test]
    fn a_failed_window_goes_directly_to_mtt_without_retrying_everything() {
        use crate::infrastructure::everything_search::Unavailable;
        use crate::workers::global_search_worker::GlobalSearchRequest;

        let (sender, requests) = std::sync::mpsc::channel();
        let (_, responses) = std::sync::mpsc::channel();
        let mut search = GlobalSearchState::new(sender, responses);
        search.engine = SearchEngine::Everything;
        search.query = "report".into();

        apply_event(
            &mut search,
            ViewEvent::Failed(Interrupted::Unavailable(Unavailable::Unresponsive)),
        );

        let source = SearchSource::MttFallback(Unavailable::Unresponsive);
        assert_eq!(search.result_source, Some(source));
        assert!(matches!(
            requests.try_recv().unwrap(),
            GlobalSearchRequest::Search { source: sent, query, .. }
                if sent == source && query == "report"
        ));
        assert!(window_query(&search).is_some());
    }

    #[test]
    fn sorts_map_to_everythings_own() {
        let mut search = search("gi");
        assert_eq!(sort(&search), Sort::NameAscending);
        search.sort_descending = true;
        assert_eq!(sort(&search), Sort::NameAscending);
        search.sort_mode = GlobalSearchSortMode::ModifiedDate;
        assert_eq!(sort(&search), Sort::ModifiedDescending);
        search.sort_mode = GlobalSearchSortMode::Name;
        assert_eq!(sort(&search), Sort::NameDescending);
    }

    #[test]
    fn only_plain_words_are_highlighted() {
        assert!(plain_words(&search("modern family s01")));
        assert!(!plain_words(&search("ext:mkv family")));
        assert!(!plain_words(&search("a | b")));
        assert!(!plain_words(&search("*.mkv")));
    }
}
