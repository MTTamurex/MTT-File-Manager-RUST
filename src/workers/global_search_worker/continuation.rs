//! Keep loading an MTT search page after page, so sorting and app-side
//! filters see every result up to the cap instead of only the first pages.
use mtt_search_protocol::search_pattern::SearchMode;

use super::{PageCursor, SearchCancellation, SearchJob, SearchSource, MAX_SEARCH_RESULTS};
use crate::app::global_search_state::service_filter::ServiceFilterSpec;

/// Items per follow-up page. One response must stay under the client's
/// response size cap (1 MiB): a single page of every remaining result
/// exceeds it when paths are long, and the search then stops after its
/// first page.
const PREFETCH_PAGE_LIMIT: u32 = 1_000;

/// The search a delivered page left off at.
pub(super) struct Delivered<'a> {
    pub query: &'a str,
    pub mode: SearchMode,
    pub source: SearchSource,
    pub filter: ServiceFilterSpec,
    pub cancellation: &'a SearchCancellation,
    pub offset: u32,
    pub delivered: u32,
    pub next_page: Option<&'a PageCursor>,
}

/// The next page to fetch, unless the search ended or reached the cap. A
/// newer UI search replaces it before it runs.
pub(super) fn next_job(page: Delivered<'_>) -> Option<SearchJob> {
    let loaded = page.offset.saturating_add(page.delivered);
    let next = page.next_page.filter(|_| page.delivered > 0)?;
    let limit = MAX_SEARCH_RESULTS
        .checked_sub(loaded)
        .filter(|&left| left > 0)?
        .min(PREFETCH_PAGE_LIMIT);
    Some(SearchJob {
        query: page.query.to_owned(),
        mode: page.mode,
        source: page.source,
        offset: loaded,
        page: Some(next.clone()),
        limit,
        filter: page.filter,
        everything_tags: None,
        trace: None,
        cancellation: page.cancellation.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delivered<'a>(
        cancellation: &'a SearchCancellation,
        next_page: Option<&'a PageCursor>,
        offset: u32,
        delivered: u32,
    ) -> Delivered<'a> {
        Delivered {
            query: "file",
            mode: SearchMode::Text,
            source: SearchSource::Mtt,
            filter: ServiceFilterSpec::default(),
            cancellation,
            offset,
            delivered,
            next_page,
        }
    }

    #[test]
    fn continues_after_any_page_until_the_cap() {
        let cancellation = SearchCancellation::default();
        let cursor = PageCursor::Session(7);
        let job = next_job(delivered(&cancellation, Some(&cursor), 100, 400)).unwrap();
        assert_eq!(job.offset, 500);
        assert_eq!(job.limit, PREFETCH_PAGE_LIMIT);
        let last = next_job(delivered(&cancellation, Some(&cursor), 9_000, 500)).unwrap();
        assert_eq!(last.limit, MAX_SEARCH_RESULTS - 9_500);
        assert_eq!(job.page, Some(cursor.clone()));

        assert!(next_job(delivered(&cancellation, Some(&cursor), 9_000, 1_000)).is_none());
        assert!(next_job(delivered(&cancellation, Some(&cursor), 0, 0)).is_none());
        assert!(next_job(delivered(&cancellation, None, 0, 100)).is_none());
    }
}
