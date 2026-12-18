//! Only an explicit, verified opening frame enables more than one request.
//! The connection's existing client slot and watchdog cover the entire session.

use std::time::{Duration, Instant};

use mtt_search_protocol::{
    decode_message, SearchRequest, SearchResponse, FOLDER_SIZE_SESSION_UNAVAILABLE,
    MAX_FOLDER_SIZE_REQUESTS,
};
use windows::Win32::Foundation::HANDLE;

use super::pipe_io::{read_message, read_message_until, send_response};
use crate::ipc_authorization::ClientIdentityError;
use crate::volume_lifecycle::VolumeLifecycle;

const NEXT_FRAME: Duration = Duration::from_millis(250);
const MAX_AGE: Duration = Duration::from_secs(10);

fn decode(pipe: HANDLE, data: &[u8]) -> Option<SearchRequest> {
    match decode_message::<SearchRequest>(data) {
        Ok(request) => match request.validate() {
            Ok(()) => return Some(request),
            Err(error) => eprintln!("[IPC] Request validation failed: {error}"),
        },
        Err(error) => eprintln!("[IPC] Failed to decode request: {error}"),
    }
    let _ = send_response(pipe, &SearchResponse::Error("Invalid request".into()));
    None
}

pub(super) fn serve(
    pipe: HANDLE,
    lifecycle: &VolumeLifecycle,
    mut verify: impl FnMut(HANDLE) -> Result<(), ClientIdentityError>,
    mut dispatch: impl FnMut(SearchRequest, &mut dyn FnMut(HANDLE) -> Result<(), ClientIdentityError>),
) {
    let Some(first) = read_message(pipe).and_then(|data| decode(pipe, &data)) else {
        return;
    };
    if !matches!(first, SearchRequest::OpenFolderSizeSession) {
        dispatch(first, &mut verify);
        return;
    }
    if let Err(error) = verify(pipe) {
        let reason = match error {
            ClientIdentityError::Unavailable(_) => FOLDER_SIZE_SESSION_UNAVAILABLE,
            ClientIdentityError::Rejected(_) => "Authorization failed",
        };
        let _ = send_response(pipe, &SearchResponse::Error(reason.into()));
        return;
    }
    if send_response(pipe, &SearchResponse::FolderSizeSessionReady).is_err() {
        return;
    }

    let end = Instant::now() + MAX_AGE;
    for _ in 0..MAX_FOLDER_SIZE_REQUESTS {
        if lifecycle.is_shutting_down() {
            break;
        }
        let deadline = end.min(Instant::now() + NEXT_FRAME);
        let Some(data) = read_message_until(pipe, Some(deadline)) else {
            break;
        };
        if lifecycle.is_shutting_down() || Instant::now() >= deadline {
            break;
        }
        let Some(request) = decode(pipe, &data) else {
            break;
        };
        if !matches!(
            request,
            SearchRequest::FolderSize { .. } | SearchRequest::FolderSizeBatch { .. }
        ) {
            let _ = send_response(pipe, &SearchResponse::Error("Invalid request".into()));
            break;
        }
        // The legacy path-only fallback is for one-shot connections. Check
        // identity again for this frame before dispatching even a single path.
        let identity = verify(pipe);
        if identity.is_err() {
            let _ = send_response(pipe, &SearchResponse::Error("Authorization failed".into()));
            break;
        }
        // Reuse only this frame's verification result. Dispatch checks access
        // and drops impersonation, leases and guards before the next read.
        dispatch(request, &mut |_| identity.clone());
    }
}
