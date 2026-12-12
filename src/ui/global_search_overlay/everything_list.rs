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
use crate::workers::global_search_worker::{SearchEngine, SearchSource};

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
        // Everything could not answer this search: MTT answers it.
        || search.everything_view.failed_for(&search.query)
    {
        return None;
    }
    let filter = search.service_filter();
    let query = WindowQuery {
        text: search.query.clone(),
        mode: search.search_mode,
        filter: filter.to_protocol(),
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
    search.pending_query_dispatch_at = None;
    search.pending_query_typed_at = None;
    search.first_page_to_render = None;
    search.release_transient_results();
    search.regex_error = None;
    search.next_page = None;
    search.total_matches = None;
    search.dispatched_filter = search.service_filter();
    if !search.everything_view.start(query, ctx) {
        return false;
    }
    search.result_source = Some(SearchSource::Everything);
    search.loading = true;
    search.in_flight_query = Some(search.query.clone());
    search.in_flight_started_at = Some(Instant::now());
    true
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
    search.loading = true;
    search.everything_view.start(
        WindowQuery {
            sort: wanted,
            ..query
        },
        ctx,
    );
}

/// Applies the pages Everything sent since the last frame.
pub(super) fn poll(search: &mut GlobalSearchState) {
    for event in search.everything_view.poll() {
        match event {
            ViewEvent::Answered { total } => {
                search.loading = false;
                search.in_flight_query = None;
                search.in_flight_started_at = None;
                search.last_search_progress_at = Some(Instant::now());
                search.total_matches = Some(u64::from(total));
            }
            ViewEvent::Failed(Interrupted::Unavailable(reason)) => {
                // Run the search again through the engine worker, which
                // answers with MTT while Everything is unavailable.
                let text = search.query.clone();
                search.everything_view.fail(&text);
                search.result_source = Some(SearchSource::MttFallback(reason));
                search.loading = true;
                search.pending_query_dispatch_at = Some(Instant::now());
            }
            ViewEvent::Failed(_) => {}
        }
    }
}

/// Keeps the selected rows while their pages leave the cache, and reads
/// the pages of selected rows not loaded yet (a range selected across
/// rows never scrolled through).
pub(super) fn pin_selection(search: &mut GlobalSearchState) {
    if search.everything_view.is_active() {
        let selected = search.selected_indices.iter().copied().collect::<Vec<_>>();
        search
            .everything_view
            .request_indices(selected.iter().copied());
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
    fn everything_serves_plain_and_filtered_searches_alone() {
        let mut search = search("gi");
        assert_eq!(window_query(&search).unwrap().text, "gi");
        search.drive_filter = Some('C');
        search.min_size_mb = Some(1);
        assert!(window_query(&search).is_some());
    }

    #[test]
    fn app_tags_mtt_and_fallbacks_use_the_loaded_list() {
        let mut search = search("gi");
        search.tag_filter = GlobalSearchTagFilter::Any;
        assert!(window_query(&search).is_none());
        let mut search = super::tests::search("gi");
        search.engine = SearchEngine::Mtt;
        assert!(window_query(&search).is_none());
        // Only the search Everything failed to answer stays with MTT.
        let mut search = super::tests::search("gi");
        search.everything_view.fail("gi");
        assert!(window_query(&search).is_none());
        search.query = "gif".into();
        assert!(window_query(&search).is_some());
        let mut search = super::tests::search("^a");
        search.search_mode = SearchMode::Regex;
        assert!(window_query(&search).is_some());
        search.drive_filter = Some('C');
        assert!(window_query(&search).is_none());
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
