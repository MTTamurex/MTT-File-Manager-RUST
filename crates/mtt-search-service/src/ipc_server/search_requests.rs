//! `Query` and `CountMatches`: paged search and one-pass counting.

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Pipes::GetNamedPipeClientProcessId;

use crate::file_index::{IndexState, RecordFilter, SubtreeScope};
use crate::ipc_authorization::{
    collect_authorized_match_count, collect_authorized_search_page, ClientIdentityError,
};
use crate::volume_indices::VolumeIndexHandle;
use crate::volume_lifecycle::VolumeLifecycle;
use mtt_search_protocol::search_pattern::{SearchPattern, INVALID_REGEX, REGEX_MATCH_FAILED};
use mtt_search_protocol::*;
use std::time::{Duration, Instant};

use super::client_access::require_index_client;
use super::pipe_io::send_response;
use super::MAX_QUERY_RESULTS;

/// Report safe search errors after the authorization layer.
fn send_error(pipe: HANDLE, error: &str) {
    if error == "Client disconnected" {
        return;
    }
    let message = if matches!(
        error,
        SEARCH_INDEX_BUSY | INVALID_REGEX | REGEX_MATCH_FAILED | SUBTREE_ROOT_UNAVAILABLE
    ) {
        error
    } else {
        eprintln!("[IPC] Authorization check failed: {}", error);
        "Authorization failed"
    };
    let _ = send_response(pipe, &SearchResponse::Error(message.to_string()));
}

/// How long resolving a `SubtreeQuery` root may wait for a busy index.
const SUBTREE_RESOLVE_WAIT: Duration = Duration::from_millis(1_500);

#[allow(clippy::too_many_arguments)]
pub(super) fn handle_query(
    pipe: HANDLE,
    volume_lifecycle: &VolumeLifecycle,
    verify: impl FnOnce(HANDLE) -> Result<(), ClientIdentityError>,
    pattern: SearchPattern<'_>,
    filter: SearchFilter,
    root: Option<&str>,
    cursor: Option<SearchCursor>,
    limit: u32,
) {
    let operation = if root.is_some() {
        "SubtreeQuery"
    } else {
        "Query"
    };
    if !require_index_client(pipe, operation, root, verify) {
        return;
    }
    let limit = (limit as usize).min(MAX_QUERY_RESULTS);
    if pattern.is_empty() {
        let _ = send_response(
            pipe,
            &SearchResponse::Results {
                items: Vec::new(),
                next_cursor: None,
            },
        );
        return;
    }

    let volume_access = volume_lifecycle.acquire_search_access();
    let mut record_filter = RecordFilter::new(&filter);
    if let Some(root) = root {
        match resolve_subtree(volume_access.handles(), root) {
            Ok(scope) => record_filter = record_filter.within(scope),
            Err(error) => return send_error(pipe, error),
        }
    }
    let page = match collect_authorized_search_page(
        pipe,
        volume_access.handles(),
        pattern,
        &record_filter,
        cursor,
        limit,
    ) {
        Ok(page) => page,
        Err(error) => return send_error(pipe, &error),
    };

    let result_count = page.items.len() as u64;
    let client_pid = page.timings.as_ref().map(|_| {
        let mut pid = 0;
        let _ = unsafe { GetNamedPipeClientProcessId(pipe, &mut pid) };
        u64::from(pid)
    });
    let _ = send_response(
        pipe,
        &SearchResponse::Results {
            items: page.items,
            next_cursor: page.next_cursor,
        },
    );
    if let Some((timings, client_pid)) = page.timings.zip(client_pid) {
        crate::startup_trace::event(
            None,
            "search_page",
            &[
                ("client_pid", client_pid),
                ("resumed", u64::from(cursor.is_some())),
                ("limit", limit as u64),
                ("candidates", timings.candidates),
                ("results", result_count),
                ("index_us", timings.index_us),
                ("authorization_us", timings.authorization_us),
            ],
        );
    }
}

/// The folder of a `SubtreeQuery` on its index. A volume that is not
/// indexed or not ready and an unknown folder all read as unavailable, so the
/// reply does not tell whether a folder the client cannot open exists.
fn resolve_subtree(
    handles: &[VolumeIndexHandle],
    root: &str,
) -> Result<SubtreeScope, &'static str> {
    let drive = root
        .chars()
        .next()
        .filter(char::is_ascii_alphabetic)
        .map(|drive| drive.to_ascii_uppercase())
        .ok_or(SUBTREE_ROOT_UNAVAILABLE)?;
    let deadline = Instant::now() + SUBTREE_RESOLVE_WAIT;
    for handle in handles {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let Some(index) = handle.try_read_for(remaining) else {
            return Err(SEARCH_INDEX_BUSY);
        };
        if index.drive_letter.to_ascii_uppercase() != drive {
            continue;
        }
        if !matches!(index.state, IndexState::Ready) {
            return Err(SUBTREE_ROOT_UNAVAILABLE);
        }
        return SubtreeScope::resolve(&index, root).ok_or(SUBTREE_ROOT_UNAVAILABLE);
    }
    Err(SUBTREE_ROOT_UNAVAILABLE)
}

pub(super) fn handle_count(
    pipe: HANDLE,
    volume_lifecycle: &VolumeLifecycle,
    verify: impl FnOnce(HANDLE) -> Result<(), ClientIdentityError>,
    pattern: SearchPattern<'_>,
    filter: SearchFilter,
) {
    if !require_index_client(pipe, "CountMatches", None, verify) {
        return;
    }
    let volume_access = volume_lifecycle.acquire_search_access();
    match collect_authorized_match_count(pipe, volume_access.handles(), pattern, &filter) {
        Ok((total, complete)) => {
            let _ = send_response(pipe, &SearchResponse::MatchCount { total, complete });
        }
        Err(error) => send_error(pipe, &error),
    }
}
