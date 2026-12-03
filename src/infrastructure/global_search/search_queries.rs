//! Paged search and match counting requests.

use mtt_search_protocol::search_pattern::{SearchMode, SearchPattern, REGEX_UNSUPPORTED};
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
    // A legacy service reports an unknown regex request as "Invalid request".
    // Validate the request fields here so a bad filter isn't mistaken for that.
    request.validate()?;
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
    pattern: SearchPattern<'_>,
    filter: &SearchFilter,
    cursor: Option<SearchCursor>,
    limit: u32,
    is_cancelled: impl Fn() -> bool,
) -> Result<Option<SearchPage>, String> {
    let text = pattern.text.to_owned();
    let filter = filter.clone();
    let request = match pattern.mode {
        SearchMode::Text => SearchRequest::Query {
            text,
            filter,
            cursor,
            limit,
        },
        SearchMode::Regex => SearchRequest::RegexQuery {
            text,
            filter,
            cursor,
            limit,
        },
    };
    match request_cancellable(&request, is_cancelled)? {
        None => Ok(None),
        Some(SearchResponse::Results { items, next_cursor }) => {
            Ok(Some(SearchPage { items, next_cursor }))
        }
        Some(SearchResponse::Error(error)) => Err(query_error(pattern.mode, error)),
        Some(_) => Err("Unexpected response type".into()),
    }
}

/// Fetch a page of text matches inside `root` and its subfolders. An older
/// service answers "Invalid request"; callers treat every error other than
/// [`mtt_search_protocol::SEARCH_INDEX_BUSY`] as "enumerate the folder instead".
pub fn subtree_search(
    text: &str,
    root: &str,
    cursor: Option<SearchCursor>,
    limit: u32,
    is_cancelled: impl Fn() -> bool,
) -> Result<Option<SearchPage>, String> {
    let request = SearchRequest::SubtreeQuery {
        text: text.to_owned(),
        root: root.to_owned(),
        filter: SearchFilter::default(),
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
    pattern: SearchPattern<'_>,
    filter: &SearchFilter,
    is_cancelled: impl Fn() -> bool,
) -> Result<Option<(u32, bool)>, String> {
    let text = pattern.text.to_owned();
    let filter = filter.clone();
    let request = match pattern.mode {
        SearchMode::Text => SearchRequest::CountMatches { text, filter },
        SearchMode::Regex => SearchRequest::CountRegexMatches { text, filter },
    };
    match request_cancellable(&request, is_cancelled)? {
        None => Ok(None),
        Some(SearchResponse::MatchCount { total, complete }) => Ok(Some((total, complete))),
        Some(SearchResponse::Error(error)) => Err(query_error(pattern.mode, error)),
        Some(_) => Err("Unexpected response type".into()),
    }
}

fn query_error(mode: SearchMode, error: String) -> String {
    if mode == SearchMode::Regex && error == "Invalid request" {
        return REGEX_UNSUPPORTED.to_owned();
    }
    error
}
