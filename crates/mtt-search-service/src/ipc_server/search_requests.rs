//! `Query` and `CountMatches`: paged search and one-pass counting.

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Pipes::GetNamedPipeClientProcessId;

use crate::ipc_authorization::{
    collect_authorized_match_count, collect_authorized_search_page, ClientIdentityError,
};
use crate::volume_lifecycle::VolumeLifecycle;
use mtt_search_protocol::*;

use super::client_access::require_index_client;
use super::pipe_io::send_response;
use super::MAX_QUERY_RESULTS;

fn truncated_query(text: String) -> String {
    if text.len() > MAX_QUERY_TEXT_LEN {
        text[..text.floor_char_boundary(MAX_QUERY_TEXT_LEN)].to_string()
    } else {
        text
    }
}

/// Errors other than a busy index reveal nothing to the client.
fn send_error(pipe: HANDLE, error: &str) {
    if error == "Client disconnected" {
        return;
    }
    let message = if error == SEARCH_INDEX_BUSY {
        SEARCH_INDEX_BUSY
    } else {
        eprintln!("[IPC] Authorization check failed: {}", error);
        "Authorization failed"
    };
    let _ = send_response(pipe, &SearchResponse::Error(message.to_string()));
}

pub(super) fn handle_query(
    pipe: HANDLE,
    volume_lifecycle: &VolumeLifecycle,
    verify: impl FnOnce(HANDLE) -> Result<(), ClientIdentityError>,
    text: String,
    filter: SearchFilter,
    cursor: Option<SearchCursor>,
    limit: u32,
) {
    if !require_index_client(pipe, "Query", None, verify) {
        return;
    }
    let limit = (limit as usize).min(MAX_QUERY_RESULTS);
    let text = truncated_query(text);
    if text.is_empty() {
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
    let page = match collect_authorized_search_page(
        pipe,
        volume_access.handles(),
        &text,
        &filter,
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

pub(super) fn handle_count(
    pipe: HANDLE,
    volume_lifecycle: &VolumeLifecycle,
    verify: impl FnOnce(HANDLE) -> Result<(), ClientIdentityError>,
    text: String,
    filter: SearchFilter,
) {
    if !require_index_client(pipe, "CountMatches", None, verify) {
        return;
    }
    let text = truncated_query(text);
    let volume_access = volume_lifecycle.acquire_search_access();
    match collect_authorized_match_count(pipe, volume_access.handles(), &text, &filter) {
        Ok((total, complete)) => {
            let _ = send_response(pipe, &SearchResponse::MatchCount { total, complete });
        }
        Err(error) => send_error(pipe, &error),
    }
}
