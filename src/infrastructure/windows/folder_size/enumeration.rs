//! Single-directory Win32 enumeration with bounded progress/cancellation intervals.
use super::{
    build_child_wide, build_search_pattern, is_dot_or_dotdot, is_junction_or_symlink,
    FolderScanResult,
};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::{HRESULT, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, HANDLE};
use windows::Win32::Storage::FileSystem::{
    FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
    FILE_ATTRIBUTE_DIRECTORY, FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
};

struct FindHandle(HANDLE);

impl Drop for FindHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = FindClose(self.0);
        }
    }
}

// An interrupted listing may have already published several batches. Keep
// those entries, but flag the partial result for export and size estimates.
fn finish_listing(mut tail: FolderScanResult, code: HRESULT) -> FolderScanResult {
    if code != ERROR_NO_MORE_FILES.to_hresult() {
        tail.inaccessible_dir_count = 1;
        tail.last_error_code = code.0;
    }
    tail
}

/// Hand off each eligible child as it is found. Each progress batch is
/// disjoint; the return value contains only the remaining entries.
pub(super) fn scan_dir_wide_local(
    dir_wide: &[u16],
    cancel: &AtomicBool,
    mut child: impl FnMut(Vec<u16>),
    mut progress: impl FnMut(FolderScanResult),
) -> FolderScanResult {
    let mut totals = FolderScanResult::default();
    if cancel.load(Ordering::Relaxed) {
        return totals;
    }
    let search = build_search_pattern(dir_wide);
    let mut find_data = WIN32_FIND_DATAW::default();
    let mut entries_since_progress = 0u16;

    unsafe {
        let handle = FindFirstFileExW(
            PCWSTR(search.as_ptr()),
            FindExInfoBasic,
            &mut find_data as *mut _ as *mut std::ffi::c_void,
            FindExSearchNameMatch,
            Some(std::ptr::null_mut()),
            FIND_FIRST_EX_LARGE_FETCH,
        );

        let handle = match handle {
            Ok(h) => h,
            // A wildcard with no matches can occur on an empty volume root.
            Err(error) if error.code() == ERROR_FILE_NOT_FOUND.to_hresult() => return totals,
            Err(error) => return finish_listing(totals, error.code()),
        };
        // Progress callbacks can unwind; always release the enumeration handle.
        let handle = FindHandle(handle);

        while !cancel.load(Ordering::Relaxed) {
            let attrs = find_data.dwFileAttributes;
            let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0;

            if is_dir {
                if !is_dot_or_dotdot(&find_data.cFileName)
                    && !is_junction_or_symlink(attrs, find_data.dwReserved0)
                {
                    totals.folder_count = totals.folder_count.saturating_add(1);
                    child(build_child_wide(dir_wide, &find_data.cFileName));
                }
            } else {
                totals.file_count = totals.file_count.saturating_add(1);
                totals.total_size = totals.total_size.saturating_add(
                    ((find_data.nFileSizeHigh as u64) << 32) | (find_data.nFileSizeLow as u64),
                );
            }

            // Large flat directories must also publish progress and observe cancellation.
            entries_since_progress += 1;
            if entries_since_progress == 256 {
                progress(std::mem::take(&mut totals));
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                entries_since_progress = 0;
            }

            if let Err(error) = FindNextFileW(handle.0, &mut find_data) {
                return finish_listing(totals, error.code());
            }
        }
    }

    totals
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::ERROR_READ_FAULT;

    #[test]
    fn a_read_error_after_a_batch_marks_the_listing_incomplete() {
        let tail = FolderScanResult {
            file_count: 1,
            total_size: 7,
            ..Default::default()
        };
        assert_eq!(finish_listing(tail, ERROR_NO_MORE_FILES.to_hresult()), tail);
        let mut result = FolderScanResult {
            file_count: 256,
            total_size: 256,
            ..Default::default()
        };
        result.merge(finish_listing(tail, ERROR_READ_FAULT.to_hresult()));
        assert_eq!(result.file_count, 257);
        assert_eq!(result.total_size, 263);
        assert_eq!(result.inaccessible_dir_count, 1);
        assert_eq!(result.last_error_code, ERROR_READ_FAULT.to_hresult().0);
    }
}
