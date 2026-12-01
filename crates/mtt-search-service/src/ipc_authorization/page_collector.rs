use mtt_search_protocol::{SearchCursor, SearchResultItem, SEARCH_INDEX_BUSY};

use super::{parent_dir_of, AuthorizedSearchPage, CLIENT_CONNECTION_CHECK_INTERVAL};
use crate::file_index::{self, ScanEnd};

/// Collects one page of results the client may see, and where the next
/// page starts.
pub(super) struct AuthorizedPageCollector {
    limit: usize,
    items: Vec<SearchResultItem>,
    candidates_checked: usize,
    /// After the last candidate fully decided (shown or rejected).
    position: Option<SearchCursor>,
}

impl AuthorizedPageCollector {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            limit,
            items: Vec::with_capacity(limit.min(1024)),
            candidates_checked: 0,
            position: None,
        }
    }

    /// Returns `false` to stop the scan: the page is full and another
    /// visible candidate exists, or `should_continue` declined.
    ///
    /// Candidates are not checked for existence: the journal keeps the index
    /// current, so a search touches the disk at most for directory access.
    pub(super) fn visit(
        &mut self,
        drive: char,
        batch: impl IntoIterator<Item = file_index::SearchResult>,
        mut parent_authorized: impl FnMut(&str, Option<file_index::DirSecurity>) -> bool,
        mut path_authorized: impl FnMut(&str) -> bool,
        mut should_continue: impl FnMut(usize) -> Result<bool, String>,
    ) -> Result<bool, String> {
        for result in batch {
            let candidate = self.candidates_checked;
            if candidate.is_multiple_of(CLIENT_CONNECTION_CHECK_INTERVAL)
                && !should_continue(candidate)?
            {
                return Ok(false);
            }
            self.candidates_checked += 1;
            let authorized = match parent_dir_of(&result.full_path) {
                Some(parent) => parent_authorized(parent, result.parent_security),
                None => path_authorized(&result.full_path),
            };
            if authorized {
                if self.items.len() == self.limit {
                    // Lookahead only: the next page starts with it.
                    return Ok(false);
                }
                if let Some(error) = result.match_error {
                    return Err(error.to_owned());
                }
                self.items.push(SearchResultItem {
                    name: result.name,
                    full_path: result.full_path,
                    is_dir: result.is_dir,
                    size: result.size,
                });
            }
            self.position = Some(SearchCursor {
                drive,
                after_frn: result.frn,
            });
        }
        Ok(true)
    }

    /// Fails with [`SEARCH_INDEX_BUSY`] when the request made no progress, so
    /// the client retries instead of receiving the same cursor back.
    pub(super) fn finish(
        self,
        end: ScanEnd,
        start: Option<SearchCursor>,
    ) -> Result<AuthorizedSearchPage, String> {
        let next_cursor = match end {
            ScanEnd::Exhausted => None,
            ScanEnd::Paused(cursor) => Some(cursor),
            ScanEnd::VisitorStopped => Some(
                self.position
                    .or(start)
                    .ok_or_else(|| SEARCH_INDEX_BUSY.to_owned())?,
            ),
        };
        if self.items.is_empty() && next_cursor.is_some() && next_cursor == start {
            return Err(SEARCH_INDEX_BUSY.to_owned());
        }
        Ok(AuthorizedSearchPage {
            items: self.items,
            next_cursor,
            timings: None,
        })
    }
}
