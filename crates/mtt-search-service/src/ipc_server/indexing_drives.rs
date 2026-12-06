//! Requests that read or change which drives are indexed.

use windows::Win32::Foundation::HANDLE;

use mtt_search_protocol::{IndexingDriveSelection, SearchResponse, DRIVE_INDEXING_DISABLED};

use crate::volume_lifecycle::VolumeLifecycle;

use super::client_access::require_trusted_metadata_client;
use super::pipe_io::send_response;

pub(super) fn handle_get(pipe: HANDLE, lifecycle: &VolumeLifecycle) {
    if !require_trusted_metadata_client(pipe, "GetIndexingDrives") {
        return;
    }
    send_current(pipe, lifecycle);
}

pub(super) fn handle_set(
    pipe: HANDLE,
    lifecycle: &VolumeLifecycle,
    selection: IndexingDriveSelection,
) {
    if !require_trusted_metadata_client(pipe, "SetIndexingDrives") {
        return;
    }
    if let Err(error) = lifecycle.drive_selection().set(selection) {
        eprintln!(
            "[IPC] SetIndexingDrives failed: {}",
            crate::redact_paths(&error)
        );
        let _ = send_response(
            pipe,
            &SearchResponse::Error("Cannot save indexing drives".into()),
        );
        return;
    }
    eprintln!(
        "[SERVICE] Indexing selection: default_on={} exceptions={:?}",
        selection.index_by_default,
        mtt_search_protocol::drive_letters(selection.exceptions)
    );
    // Discovery stops indexers of newly disabled drives and starts the ones
    // turned back on.
    lifecycle.wake_discovery();
    send_current(pipe, lifecycle);
}

/// Answers a request about a drive whose indexing is off. Returns true when
/// the request was answered and must stop here.
pub(super) fn reject_if_disabled(
    pipe: HANDLE,
    lifecycle: &VolumeLifecycle,
    drive_letter: char,
) -> bool {
    if !lifecycle.drive_selection().is_disabled(drive_letter) {
        return false;
    }
    let _ = send_response(
        pipe,
        &SearchResponse::Error(DRIVE_INDEXING_DISABLED.to_string()),
    );
    true
}

fn send_current(pipe: HANDLE, lifecycle: &VolumeLifecycle) {
    let _ = send_response(
        pipe,
        &SearchResponse::IndexingDrives(lifecycle.drive_selection().state()),
    );
}
