//! One page of global search results: service matches first, then matches
//! from the session index (volumes the service does not index).

use mtt_search_protocol::search_pattern::{NameMatcher, SearchPattern};
use mtt_search_protocol::{SearchCursor, SearchFilter, SearchResultItem};

use super::{append_unique_items, is_transient_ipc_error, SearchCancellation};
use crate::infrastructure::global_search::{self, SearchPage};
use crate::infrastructure::user_session_search::UserSessionSearchIndex;

const SEARCH_RETRY_COUNT: usize = 2;

/// Where the next page of a search starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageCursor {
    /// Resume the service index scan.
    Service(SearchCursor),
    /// The service is exhausted: continue with this many session matches
    /// already consumed.
    Session(usize),
    /// Continue from a checked position in the Everything index.
    Everything(crate::infrastructure::everything_search::Cursor),
}

pub(super) struct FetchedPage {
    pub items: Vec<SearchResultItem>,
    pub next_page: Option<PageCursor>,
}

/// Run a cancellable service call, retrying a transient failure once.
/// `Ok(None)` means cancelled.
pub(super) fn with_retry<T>(
    cancellation: &SearchCancellation,
    mut call: impl FnMut(&dyn Fn() -> bool) -> Result<Option<T>, String>,
) -> Result<Option<T>, String> {
    let is_cancelled = || cancellation.is_cancelled();
    let mut last_error = None;
    for attempt in 0..SEARCH_RETRY_COUNT {
        let result = call(&is_cancelled);
        if cancellation.is_cancelled() {
            return Ok(None);
        }
        match result {
            Ok(value) => return Ok(value),
            Err(error) => {
                let transient = is_transient_ipc_error(&error);
                last_error = Some(error);
                if !transient || attempt + 1 >= SEARCH_RETRY_COUNT {
                    break;
                }

                let _ = global_search::warm_index();
                let retry_at = std::time::Instant::now() + std::time::Duration::from_millis(300);
                while let Some(remaining) =
                    retry_at.checked_duration_since(std::time::Instant::now())
                {
                    if cancellation.is_cancelled() {
                        return Ok(None);
                    }
                    std::thread::sleep(remaining.min(std::time::Duration::from_millis(15)));
                }
            }
        }
    }
    Err(last_error.unwrap_or_else(|| "Search service query failed".to_string()))
}

/// A service page with at least one item, or the end of the index. Empty
/// pages only mean the scan paused at its time budget, so they are resumed
/// right away; the service fails instead of returning a page without progress.
fn service_page(
    pattern: SearchPattern<'_>,
    filter: &SearchFilter,
    mut cursor: Option<SearchCursor>,
    limit: u32,
    cancellation: &SearchCancellation,
) -> Result<Option<SearchPage>, String> {
    loop {
        let Some(page) = with_retry(cancellation, |is_cancelled| {
            global_search::search(pattern, filter, cursor, limit, is_cancelled)
        })?
        else {
            return Ok(None);
        };
        if !page.items.is_empty() || page.next_cursor.is_none() {
            return Ok(Some(page));
        }
        cursor = page.next_cursor;
    }
}

pub(super) fn fetch_page(
    session_index: &UserSessionSearchIndex,
    pattern: SearchPattern<'_>,
    matcher: &mut NameMatcher,
    filter: &SearchFilter,
    page: Option<PageCursor>,
    limit: u32,
    cancellation: &SearchCancellation,
) -> Result<Option<FetchedPage>, String> {
    let (items, session_offset) = match page {
        Some(PageCursor::Session(offset)) => (Vec::new(), offset),
        page => {
            let cursor = match page {
                Some(PageCursor::Service(cursor)) => Some(cursor),
                _ => None,
            };
            let Some(service) = service_page(pattern, filter, cursor, limit, cancellation)? else {
                return Ok(None);
            };
            if let Some(next) = service.next_cursor {
                return Ok(Some(FetchedPage {
                    items: service.items,
                    next_page: Some(PageCursor::Service(next)),
                }));
            }
            (service.items, 0)
        }
    };
    Ok(with_session_matches(
        items,
        session_offset,
        limit as usize,
        |offset, limit| {
            session_index.search_matching(matcher, filter, offset, limit, || {
                cancellation.is_cancelled()
            })
        },
    )?)
}

/// Fill the page with session matches starting at `offset`.
/// `search_session(offset, limit)` returns matches and whether more follow, or
/// `Ok(None)` if cancelled.
pub(super) fn with_session_matches(
    mut items: Vec<SearchResultItem>,
    offset: usize,
    limit: usize,
    search_session: impl FnOnce(
        usize,
        usize,
    ) -> Result<Option<(Vec<SearchResultItem>, bool)>, &'static str>,
) -> Result<Option<FetchedPage>, &'static str> {
    let room = limit.saturating_sub(items.len());
    let Some((local_items, local_has_more)) = search_session(offset, room.max(1))? else {
        return Ok(None);
    };
    if room == 0 {
        let more = !local_items.is_empty() || local_has_more;
        return Ok(Some(FetchedPage {
            items,
            next_page: more.then_some(PageCursor::Session(offset)),
        }));
    }
    let consumed = local_items.len();
    append_unique_items(&mut items, local_items, limit);
    Ok(Some(FetchedPage {
        items,
        next_page: local_has_more.then_some(PageCursor::Session(offset + consumed)),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str) -> SearchResultItem {
        SearchResultItem {
            name: name.into(),
            full_path: format!(r"C:\Data\{name}"),
            is_dir: false,
            size: 0,
        }
    }

    fn names(page: &FetchedPage) -> Vec<&str> {
        page.items.iter().map(|item| item.name.as_str()).collect()
    }

    #[test]
    fn session_matches_fill_the_rest_of_the_last_service_page() {
        let page = with_session_matches(vec![item("service.txt")], 0, 3, |offset, limit| {
            assert_eq!((offset, limit), (0, 2));
            Ok(Some((vec![item("service.txt"), item("local.txt")], true)))
        })
        .unwrap()
        .unwrap();

        assert_eq!(names(&page), ["service.txt", "local.txt"]);
        assert_eq!(page.next_page, Some(PageCursor::Session(2)));
    }

    #[test]
    fn a_full_page_only_probes_for_session_matches() {
        let page = with_session_matches(vec![item("a.txt")], 4, 1, |offset, limit| {
            assert_eq!((offset, limit), (4, 1));
            Ok(Some((vec![item("b.txt")], false)))
        })
        .unwrap()
        .unwrap();

        assert_eq!(names(&page), ["a.txt"]);
        assert_eq!(page.next_page, Some(PageCursor::Session(4)));

        let page = with_session_matches(vec![item("a.txt")], 4, 1, |_, _| {
            Ok(Some((Vec::new(), false)))
        })
        .unwrap()
        .unwrap();
        assert_eq!(page.next_page, None);
    }
}
