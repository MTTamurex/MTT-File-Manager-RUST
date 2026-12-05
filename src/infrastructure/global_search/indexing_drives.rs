//! Read and change which drives the search service indexes.

use mtt_search_protocol::{SearchRequest, SearchResponse};
use windows::Win32::Foundation::CloseHandle;

use super::{open_pipe, read_validated_response, write_message, CONTROL_PIPE_IO_TIMEOUT_MS};

/// Drive letters whose indexing is turned off.
pub fn get_indexing_drives() -> Result<Vec<char>, String> {
    exchange(&SearchRequest::GetIndexingDrives)
}

/// Turns indexing off for `disabled` and on for every other drive. Returns
/// the set the service applied.
pub fn set_indexing_drives(disabled: Vec<char>) -> Result<Vec<char>, String> {
    exchange(&SearchRequest::SetIndexingDrives { disabled })
}

fn exchange(request: &SearchRequest) -> Result<Vec<char>, String> {
    let pipe = open_pipe()?;
    let result = (|| {
        write_message(pipe, request)?;
        match read_validated_response(pipe, CONTROL_PIPE_IO_TIMEOUT_MS)? {
            SearchResponse::IndexingDrives { disabled } => Ok(disabled),
            SearchResponse::Error(error) => Err(error),
            _ => Err("Unexpected response type".into()),
        }
    })();
    unsafe {
        let _ = CloseHandle(pipe);
    }
    result
}
