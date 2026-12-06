//! Read and change which drives the search service indexes.

use mtt_search_protocol::{
    IndexingDriveSelection, IndexingDrivesState, SearchRequest, SearchResponse,
};
use windows::Win32::Foundation::CloseHandle;

use super::{open_pipe, read_validated_response, write_message, CONTROL_PIPE_IO_TIMEOUT_MS};

/// Which drives the service indexes.
pub fn get_indexing_drives() -> Result<IndexingDrivesState, String> {
    exchange(&SearchRequest::GetIndexingDrives)
}

/// Replaces which drives the service indexes. Returns the state after the
/// change.
pub fn set_indexing_drives(
    selection: IndexingDriveSelection,
) -> Result<IndexingDrivesState, String> {
    exchange(&SearchRequest::SetIndexingDrives { selection })
}

fn exchange(request: &SearchRequest) -> Result<IndexingDrivesState, String> {
    let pipe = open_pipe()?;
    let result = (|| {
        write_message(pipe, request)?;
        match read_validated_response(pipe, CONTROL_PIPE_IO_TIMEOUT_MS)? {
            SearchResponse::IndexingDrives(state) => Ok(state),
            SearchResponse::Error(error) => Err(error),
            _ => Err("Unexpected response type".into()),
        }
    })();
    unsafe {
        let _ = CloseHandle(pipe);
    }
    result
}
