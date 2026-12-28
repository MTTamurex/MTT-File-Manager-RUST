//! One page of global search results: service matches first, then matches
//! from the session index (volumes the service does not index).

use mtt_search_protocol::search_pattern::NameMatcher;
use mtt_search_protocol::{SearchCursor, SearchResultItem};

use super::{append_unique_items, is_transient_ipc_error, SearchCancellation};
use crate::app::global_search_state::service_filter::SearchFilter;
use crate::infrastructure::global_search::{self, SearchPage};
use crate::infrastructure::user_session_search::UserSessionSearchIndex;

const SEARCH_RETRY_COUNT: usize = 2;

/// Where the next page of a search starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageCursor {
    /// The service cursor describes scan progress, which can be on a volume
    /// skipped by the filter. Keep the request position separately.
    Service {
        request: usize,
        cursor: Option<SearchCursor>,
    },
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
/// right away. Long paths may exceed the byte limit even with just 1,000
/// rows. Retry a smaller page at the same cursor without raising that limit.
fn service_page(
    mut cursor: Option<SearchCursor>,
    mut limit: u32,
    mut fetch: impl FnMut(Option<SearchCursor>, u32) -> Result<Option<SearchPage>, String>,
) -> Result<Option<SearchPage>, String> {
    loop {
        let page = match fetch(cursor, limit) {
            Err(error) if error == global_search::RESPONSE_TOO_LARGE && limit > 1 => {
                limit /= 2;
                continue;
            }
            Err(error) => return Err(error),
            Ok(None) => return Ok(None),
            Ok(Some(page)) => page,
        };
        if cursor.is_some() && cursor == page.next_cursor {
            return Err("Search cursor did not advance".into());
        }
        if !page.items.is_empty() || page.next_cursor.is_none() {
            return Ok(Some(page));
        }
        cursor = page.next_cursor;
    }
}

/// Each selected letter has its own service scan. Skip empty scans without
/// publishing an empty first page or losing the remaining drives.
fn service_pages(
    filter: &SearchFilter,
    page: Option<PageCursor>,
    mut fetch: impl FnMut(
        &mtt_search_protocol::SearchFilter,
        Option<SearchCursor>,
    ) -> Result<Option<SearchPage>, String>,
) -> Result<Option<FetchedPage>, String> {
    let (start, mut cursor) = match page {
        Some(PageCursor::Service { request, cursor }) => (request, cursor),
        _ => (0, None),
    };
    let mut requests = filter.requests().enumerate().skip(start).peekable();
    while let Some((request, scope)) = requests.next() {
        let Some(page) = fetch(&scope, cursor.take())? else {
            return Ok(None);
        };
        if page.items.is_empty() {
            continue;
        }
        let next_page = if let Some(cursor) = page.next_cursor {
            Some(PageCursor::Service {
                request,
                cursor: Some(cursor),
            })
        } else {
            requests.peek().map(|(request, _)| PageCursor::Service {
                request: *request,
                cursor: None,
            })
        };
        return Ok(Some(FetchedPage {
            items: page.items,
            next_page,
        }));
    }
    Ok(Some(FetchedPage {
        items: Vec::new(),
        next_page: None,
    }))
}

pub(super) fn fetch_page(
    session_index: &UserSessionSearchIndex,
    matcher: &mut NameMatcher,
    filter: &SearchFilter,
    page: Option<PageCursor>,
    limit: u32,
    cancellation: &SearchCancellation,
    mut fetch: impl FnMut(
        &mtt_search_protocol::SearchFilter,
        Option<SearchCursor>,
        u32,
    ) -> Result<Option<SearchPage>, String>,
) -> Result<Option<FetchedPage>, String> {
    let (items, session_offset) = match page {
        Some(PageCursor::Session(offset)) => (Vec::new(), offset),
        page => {
            let Some(service) = service_pages(filter, page, |scope, cursor| {
                service_page(cursor, limit, |cursor, size| fetch(scope, cursor, size))
            })?
            else {
                return Ok(None);
            };
            if service.next_page.is_some() {
                return Ok(Some(service));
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
    fn oversized_page_resumes_at_the_last_scan_position_with_a_smaller_limit() {
        let cursor = SearchCursor {
            drive: 'D',
            after_frn: 12,
        };
        let mut calls = Vec::new();
        let result = service_page(None, 1_000, |position, limit| {
            calls.push((position, limit));
            match calls.len() {
                1 => Ok(Some(SearchPage {
                    items: vec![],
                    next_cursor: Some(cursor),
                })),
                2 => Err(global_search::RESPONSE_TOO_LARGE.into()),
                3 => Ok(Some(SearchPage {
                    items: vec![item("file.ts")],
                    next_cursor: None,
                })),
                _ => panic!("unexpected retry"),
            }
        })
        .unwrap()
        .unwrap();
        assert_eq!(result.items[0].name, "file.ts");
        assert_eq!(
            calls,
            [(None, 1_000), (Some(cursor), 1_000), (Some(cursor), 500)]
        );
    }

    #[test]
    fn scan_stops_on_cancellation_stalled_cursor_or_oversized_single_row() {
        let cursor = Some(SearchCursor {
            drive: 'C',
            after_frn: 7,
        });
        assert!(service_page(cursor, 1, |_, _| Ok(None)).unwrap().is_none());
        let too_large = global_search::RESPONSE_TOO_LARGE;
        assert!(service_page(cursor, 1, |_, _| Err(too_large.into())).is_err());
        assert!(service_page(cursor, 1, |position, _| {
            Ok(Some(SearchPage {
                items: vec![],
                next_cursor: position,
            }))
        })
        .is_err());
    }

    #[test]
    fn selected_drives_resume_independently_across_empty_and_large_volumes() {
        let mut filter = SearchFilter::default();
        for drive in ['D', 'E', 'F'] {
            filter.drives.set(drive, true);
        }
        let mut next = None;
        let mut seen = std::collections::HashSet::new();
        loop {
            let page = service_pages(&filter, next, |scope, cursor| {
                let drive = scope.drive.unwrap();
                let count = match drive {
                    'D' => 12_000,
                    'E' => 0,
                    'F' => 33_551,
                    _ => panic!("unselected drive"),
                };
                let start = cursor.map_or(0, |cursor| {
                    assert_eq!(cursor.drive, drive);
                    cursor.after_frn + 1
                });
                let end = (start + 1_000).min(count);
                let items = (start..end)
                    .map(|i| SearchResultItem {
                        name: format!("file_{i}.ts"),
                        full_path: format!(r"{drive}:\file_{i}.ts"),
                        is_dir: false,
                        size: 1,
                    })
                    .collect();
                Ok(Some(SearchPage {
                    items,
                    next_cursor: (end < count).then(|| SearchCursor {
                        drive,
                        after_frn: end - 1,
                    }),
                }))
            })
            .unwrap()
            .unwrap();
            assert!(!page.items.is_empty());
            for item in page.items {
                assert!(seen.insert(item.full_path));
            }
            next = page.next_page;
            if next.is_none() {
                break;
            }
        }
        assert_eq!(seen.len(), 45_551);
        assert!(seen.contains(r"F:\file_33550.ts"));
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
