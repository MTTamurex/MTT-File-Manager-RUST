//! Continue an MTT search from the last delivered page. The visible rows
//! determine when to ask; only the engine's cursor and raw count say where.
use std::time::Instant;

use crate::app::global_search_state::GlobalSearchState;
use crate::workers::global_search_worker::{GlobalSearchRequest, SearchSource, MTT_PAGE_LIMIT};

pub(super) fn load_near_end(
    search: &mut GlobalSearchState,
    shown: usize,
    visible_end: usize,
    screen: usize,
) {
    if shown.saturating_sub(visible_end) > screen * 2
        || search.loading
        || search.next_page.is_none()
        || search.search_cancellation.is_cancelled()
        || search.pending_query_dispatch_at.is_some()
        || search.query.is_empty()
        || search.regex_error.is_some()
        || search.rename_state.is_some()
        || search.service_filter() != search.dispatched_filter
        || search.service_results_loaded == 0
    {
        return;
    }
    let Some(source @ (SearchSource::Mtt | SearchSource::MttFallback(_))) = search.result_source
    else {
        return;
    };
    let offset = search.service_results_loaded;
    let request = GlobalSearchRequest::Search {
        query: search.query.clone(),
        mode: search.search_mode,
        source,
        offset,
        page: search.next_page.clone(),
        limit: MTT_PAGE_LIMIT,
        filter: search.dispatched_filter,
        everything_tags: None,
        trace: None,
        cancellation: search.search_cancellation.clone(),
    };
    if let Err(error) = search.sender.send(request) {
        // A disconnected channel cannot recover. Avoid retrying on every
        // frame and leave the last successful page's position intact.
        search.search_cancellation.cancel();
        log::error!("[GLOBAL-SEARCH] Failed to queue next page: {error}");
        return;
    }
    search.next_page = None;
    search.loading = true;
    search.requested_offset = offset;
    search.requested_limit = MTT_PAGE_LIMIT;
    search.in_flight_query = Some(search.query.clone());
    search.in_flight_started_at = Some(Instant::now());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::global_search_overlay::query_dispatch;
    use crate::workers::global_search_worker::PageCursor;
    use std::sync::mpsc;

    fn state() -> (GlobalSearchState, mpsc::Receiver<GlobalSearchRequest>) {
        let (sender, requests) = mpsc::channel();
        let (_, receiver) = mpsc::channel();
        let mut search = GlobalSearchState::new(sender, receiver);
        search.query = "*.ts".into();
        search.result_source = Some(SearchSource::Mtt);
        search.service_results_loaded = 10_000;
        search.total_matches = Some(45_551);
        search.next_page = Some(PageCursor::Session(23));
        (search, requests)
    }

    #[test]
    fn one_request_at_a_time_even_after_the_old_limit() {
        let (mut search, requests) = state();
        search.scroll_offset_y = 900.;
        search.select_single_result(8);
        load_near_end(&mut search, 9999, 100, 10);
        assert!(requests.try_recv().is_err());
        for offset in [10_000, 11_000, 45_000] {
            search.service_results_loaded = offset;
            search.next_page = Some(PageCursor::Session(23));
            search.loading = false;
            for _ in 0..3 {
                load_near_end(&mut search, 9999, 9980, 10);
            }
            assert!(matches!(
                requests.try_recv().unwrap(),
                GlobalSearchRequest::Search {
                    offset: sent, page: Some(PageCursor::Session(23)), limit: MTT_PAGE_LIMIT, ..
                } if sent == offset
            ));
            assert!(requests.try_recv().is_err());
            assert_eq!(search.scroll_offset_y, 900.);
            assert_eq!(search.selected_index, Some(8));
            assert_eq!(search.total_matches, Some(45_551));
        }
        search.loading = false;
        load_near_end(&mut search, 9999, 9999, 10);
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn failed_dispatch_keeps_the_cursor_and_does_not_start_loading() {
        let (mut search, requests) = state();
        drop(requests);
        load_near_end(&mut search, 10_000, 10_000, 10);
        assert!(!search.loading);
        assert!(search.search_cancellation.is_cancelled());
        assert_eq!(search.next_page, Some(PageCursor::Session(23)));
        assert_eq!(search.service_results_loaded, 10_000);
        assert!(search.in_flight_query.is_none());
    }

    #[test]
    fn preselection_survives_an_empty_query_and_is_sent_on_the_first_page() {
        let (mut search, requests) = state();
        search.active = true;
        search.query.clear();
        search.drive_filter.set('D', true);
        search.drive_filter.set('F', true);
        let ctx = eframe::egui::Context::default();
        query_dispatch::clear_while_empty(&mut search);
        query_dispatch::refilter_if_changed(&mut search, &ctx);
        query_dispatch::dispatch_if_due(&mut search, &ctx);
        assert!(requests.try_recv().is_err());
        search.query = "*.ts".into();
        query_dispatch::query_edited(&mut search);
        query_dispatch::dispatch_if_due(&mut search, &ctx);
        assert!(matches!(
            requests.try_recv().unwrap(),
            GlobalSearchRequest::Search { offset: 0, page: None, filter, .. }
                if filter.drives.letters() == ['D', 'F']
        ));
    }

    #[test]
    fn continuation_uses_the_answering_engine_even_during_fallback() {
        use crate::infrastructure::everything_search::Unavailable;
        use crate::workers::global_search_worker::SearchEngine;

        let (mut search, requests) = state();
        search.engine = SearchEngine::Everything;
        search.result_source = Some(SearchSource::Everything);
        load_near_end(&mut search, 50, 50, 10);
        assert!(requests.try_recv().is_err());
        search.result_source = Some(SearchSource::MttFallback(Unavailable::Missing));
        load_near_end(&mut search, 50, 50, 10);
        assert!(matches!(
            requests.try_recv().unwrap(),
            GlobalSearchRequest::Search {
                source: SearchSource::MttFallback(Unavailable::Missing),
                offset: 10_000,
                ..
            }
        ));
    }

    #[test]
    fn empty_filtered_page_continues_and_drive_change_cancels_it() {
        let (mut search, requests) = state();
        let ctx = eframe::egui::Context::default();
        load_near_end(&mut search, 0, 0, 0);
        let GlobalSearchRequest::Search { cancellation, .. } = requests.try_recv().unwrap() else {
            panic!("missing page");
        };
        search.drive_filter.set('D', true);
        search.drive_filter.set('E', true);
        query_dispatch::refilter_if_changed(&mut search, &ctx);
        query_dispatch::dispatch_if_due(&mut search, &ctx);
        assert!(cancellation.is_cancelled());
        assert_eq!(search.total_matches, None);
        assert!(matches!(
            requests.try_recv().unwrap(),
            GlobalSearchRequest::Search { offset: 0, page: None, filter, .. }
                if filter.drives.letters() == ['D', 'E']
        ));
    }
}
