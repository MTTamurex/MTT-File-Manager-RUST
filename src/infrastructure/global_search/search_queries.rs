//! Paged search and match counting requests.

use mtt_search_protocol::{
    SearchCursor, SearchFilter, SearchRequest, SearchResponse, SearchResultItem,
};
use windows::Win32::Foundation::CloseHandle;

use super::{
    open_pipe, read_response_cancellable, write_message, DEFAULT_MAX_RESPONSE_PAYLOAD,
    SEARCH_PIPE_IO_TIMEOUT_MS,
};

pub struct SearchPage {
    pub items: Vec<SearchResultItem>,
    /// `None` once the service index is exhausted.
    pub next_cursor: Option<SearchCursor>,
}

/// Send one request and wait for its response. `Ok(None)` means cancelled.
fn request_cancellable(
    request: &SearchRequest,
    is_cancelled: impl Fn() -> bool,
) -> Result<Option<SearchResponse>, String> {
    if is_cancelled() {
        return Ok(None);
    }
    let pipe = open_pipe()?;
    let result = (|| {
        if is_cancelled() {
            return Ok(None);
        }
        write_message(pipe, request)?;
        let Some(response) = read_response_cancellable::<SearchResponse, _>(
            pipe,
            SEARCH_PIPE_IO_TIMEOUT_MS,
            SEARCH_PIPE_IO_TIMEOUT_MS,
            DEFAULT_MAX_RESPONSE_PAYLOAD,
            &is_cancelled,
        )?
        else {
            return Ok(None);
        };
        response.validate()?;
        Ok(Some(response))
    })();
    unsafe {
        let _ = CloseHandle(pipe);
    }
    result
}

/// Fetch the search page that starts after `cursor` (`None`: the first page).
pub fn search(
    query: &str,
    filter: &SearchFilter,
    cursor: Option<SearchCursor>,
    limit: u32,
    is_cancelled: impl Fn() -> bool,
) -> Result<Option<SearchPage>, String> {
    let request = SearchRequest::Query {
        text: query.to_string(),
        filter: filter.clone(),
        cursor,
        limit,
    };
    match request_cancellable(&request, is_cancelled)? {
        None => Ok(None),
        Some(SearchResponse::Results { items, next_cursor }) => {
            Ok(Some(SearchPage { items, next_cursor }))
        }
        Some(SearchResponse::Error(error)) => Err(error),
        Some(_) => Err("Unexpected response type".into()),
    }
}

/// Count the service matches the client may see. Returns `(total, complete)`.
pub fn count_matches(
    query: &str,
    filter: &SearchFilter,
    is_cancelled: impl Fn() -> bool,
) -> Result<Option<(u32, bool)>, String> {
    let request = SearchRequest::CountMatches {
        text: query.to_string(),
        filter: filter.clone(),
    };
    match request_cancellable(&request, is_cancelled)? {
        None => Ok(None),
        Some(SearchResponse::MatchCount { total, complete }) => Ok(Some((total, complete))),
        Some(SearchResponse::Error(error)) => Err(error),
        Some(_) => Err("Unexpected response type".into()),
    }
}
