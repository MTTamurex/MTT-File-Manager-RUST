//! HDD-optimized directory listing using Win32 APIs
//!
//! This module provides optimized directory scanning for mechanical HDDs using:
//! - FindFirstFileExW with FIND_FIRST_EX_LARGE_FETCH for sequential reads
//! - FindExInfoBasic to skip 8.3 short name generation
//! - One-pass metadata extraction from WIN32_FIND_DATAW
//! - Batched results to minimize channel contention
//! - Thread priority management for HDD operations

use std::path::Path;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_NO_MORE_FILES, HANDLE};
use windows::Win32::Storage::FileSystem::{
    FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_NORMAL,
};

use crate::domain::file_entry::FileEntry;
use crate::infrastructure::onedrive;
use crate::infrastructure::windows::directory_entry_filter::should_include_directory_entry;

/// Batch size for sending results via channel (reduces lock contention)
const BATCH_SIZE: usize = 500;

/// FindFirstFile(W/ExW) searches require FindClose, including on early return.
pub(crate) struct FindHandle(HANDLE);

impl FindHandle {
    /// # Safety
    /// `handle` must be a newly opened search owned by the caller.
    pub(crate) unsafe fn new(handle: HANDLE) -> Self {
        Self(handle)
    }

    pub(crate) fn next(&self, data: &mut WIN32_FIND_DATAW) -> windows::core::Result<()> {
        unsafe { FindNextFileW(self.0, data) }
    }
}

impl Drop for FindHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = FindClose(self.0);
        }
    }
}

pub(crate) fn has_next_file(result: windows::core::Result<()>) -> windows::core::Result<bool> {
    match result {
        Ok(()) => Ok(true),
        Err(error) if error.code() == ERROR_NO_MORE_FILES.to_hresult() => Ok(false),
        Err(error) => Err(error),
    }
}

/// HDD-optimized directory entry with metadata from WIN32_FIND_DATAW
#[derive(Debug, Clone)]
pub struct HddDirectoryEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: u64,
    pub attributes: u32,
}

/// Read directory contents optimized for HDD performance
///
/// Uses FindFirstFileExW with LARGE_FETCH flag to read directory table in chunks,
/// minimizing seek operations on mechanical drives.
pub fn read_directory_hdd_optimized(
    path: &Path,
    is_onedrive: bool,
    show_hidden: bool,
) -> Result<Vec<FileEntry>, String> {
    // Set thread priority to normal/above normal for HDD operations
    // Background priority causes HDD head to seek away for other tasks
    unsafe {
        let thread = GetCurrentThread();
        let _ = SetThreadPriority(thread, THREAD_PRIORITY_NORMAL);
    }

    let result = open_directory(path).and_then(|(handle, data)| {
        let mut entries = Vec::new();
        visit_entries(
            path,
            is_onedrive,
            show_hidden,
            data,
            |data| handle.next(data),
            |entry| entries.push(entry),
        )?;
        Ok(entries)
    });

    // Reset thread priority after operation
    unsafe {
        let thread = GetCurrentThread();
        let _ = SetThreadPriority(thread, THREAD_PRIORITY_NORMAL);
    }

    result
}

/// Get batches of directory entries for HDD optimization
///
/// Builds batches during enumeration (true streaming) instead of
/// collecting all entries first and splitting afterwards.
/// Returns entries in chunks of BATCH_SIZE to minimize channel contention.
pub fn read_directory_hdd_batched(
    path: &Path,
    is_onedrive: bool,
    show_hidden: bool,
) -> Result<Vec<Vec<FileEntry>>, String> {
    // Set thread priority to normal for HDD operations
    unsafe {
        let thread = GetCurrentThread();
        let _ = SetThreadPriority(thread, THREAD_PRIORITY_NORMAL);
    }

    let result = open_directory(path).and_then(|(handle, data)| {
        collect_batches(path, is_onedrive, show_hidden, data, |data| {
            handle.next(data)
        })
    });

    // Reset thread priority after operation
    unsafe {
        let thread = GetCurrentThread();
        let _ = SetThreadPriority(thread, THREAD_PRIORITY_NORMAL);
    }

    result
}

/// Internal batched implementation — builds Vec<Vec<FileEntry>> during
/// the FindFirstFileExW loop, avoiding the double-pass of collect-then-split.
fn collect_batches(
    path: &Path,
    is_onedrive: bool,
    show_hidden: bool,
    data: WIN32_FIND_DATAW,
    next: impl FnMut(&mut WIN32_FIND_DATAW) -> windows::core::Result<()>,
) -> Result<Vec<Vec<FileEntry>>, String> {
    let mut batches = Vec::new();
    let mut current_batch = Vec::with_capacity(BATCH_SIZE);
    visit_entries(path, is_onedrive, show_hidden, data, next, |entry| {
        current_batch.push(entry);
        if current_batch.len() == BATCH_SIZE {
            batches.push(std::mem::replace(
                &mut current_batch,
                Vec::with_capacity(BATCH_SIZE),
            ));
        }
    })?;

    if !current_batch.is_empty() {
        batches.push(current_batch);
    }

    Ok(batches)
}

fn open_directory(path: &Path) -> Result<(FindHandle, WIN32_FIND_DATAW), String> {
    let search_path = if path.to_string_lossy().ends_with('\\') {
        format!("{}*", path.display())
    } else {
        format!("{}\\*", path.display())
    };

    // Convert to wide string
    let wide_path: Vec<u16> = search_path
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    let mut find_data = WIN32_FIND_DATAW::default();
    let handle = unsafe {
        let handle = FindFirstFileExW(
            PCWSTR(wide_path.as_ptr()),
            FindExInfoBasic, // Skip 8.3 short name generation
            &mut find_data as *mut _ as *mut std::ffi::c_void,
            FindExSearchNameMatch,      // Standard name matching
            Some(std::ptr::null_mut()), // No additional search criteria
            FIND_FIRST_EX_LARGE_FETCH,  // Critical: Read larger directory chunks
        )
        .map_err(|error| format!("Failed to open directory: {error}"))?;
        FindHandle::new(handle)
    };
    Ok((handle, find_data))
}

fn visit_entries(
    path: &Path,
    is_onedrive: bool,
    show_hidden: bool,
    mut data: WIN32_FIND_DATAW,
    mut next: impl FnMut(&mut WIN32_FIND_DATAW) -> windows::core::Result<()>,
    mut push: impl FnMut(FileEntry),
) -> Result<(), String> {
    loop {
        let filename = extract_filename(&data.cFileName)?;
        if filename != "."
            && filename != ".."
            && should_include_directory_entry(&filename, data.dwFileAttributes, show_hidden)
        {
            push(create_file_entry(&data, path, &filename, is_onedrive)?);
        }
        // Filtered records must take the same error path as visible records.
        if !has_next_file(next(&mut data)).map_err(|error| error.to_string())? {
            return Ok(());
        }
    }
}

/// Extract filename from wide character array
pub(crate) fn extract_filename(wide_name: &[u16]) -> Result<String, String> {
    let len = wide_name
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(wide_name.len());

    if len == 0 {
        return Err("Empty filename".to_string());
    }

    Ok(String::from_utf16_lossy(&wide_name[0..len]))
}

/// Create FileEntry from WIN32_FIND_DATAW in one pass
pub(crate) fn create_file_entry(
    find_data: &WIN32_FIND_DATAW,
    base_path: &Path,
    filename: &str,
    is_onedrive: bool,
) -> Result<FileEntry, String> {
    let full_path = base_path.join(filename);

    // Extract attributes
    let attributes = find_data.dwFileAttributes;
    let is_hidden = (attributes & FILE_ATTRIBUTE_HIDDEN.0) != 0;
    let is_directory = (attributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0;

    // Handle archive files as directories
    let mut is_dir = is_directory;
    let is_archive = crate::domain::file_entry::is_archive_extension(filename);
    if !is_dir && is_archive {
        is_dir = true;
    }

    // Extract file size (combine high and low 32-bit values)
    let size = if is_dir && !is_archive {
        0
    } else {
        ((find_data.nFileSizeHigh as u64) << 32) | (find_data.nFileSizeLow as u64)
    };

    // Extract modification time (Windows FILETIME to Unix timestamp)
    let ft = find_data.ftLastWriteTime;
    let windows_ticks = ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
    let modified = if windows_ticks > 116444736000000000 {
        (windows_ticks - 116444736000000000) / 10_000_000
    } else {
        0
    };

    // Extract creation time (Windows FILETIME to Unix timestamp)
    let ft_created = find_data.ftCreationTime;
    let created_ticks =
        ((ft_created.dwHighDateTime as u64) << 32) | (ft_created.dwLowDateTime as u64);
    let created = if created_ticks > 116444736000000000 {
        Some((created_ticks - 116444736000000000) / 10_000_000).filter(|&c| c > 0)
    } else {
        None
    };

    // Get sync status from attributes (OneDrive flags are already included)
    let sync_status = onedrive::get_sync_status(attributes, is_onedrive);

    Ok(FileEntry {
        path: full_path,
        name: filename.to_string(),
        is_dir,
        size,
        modified,
        created,
        folder_cover: None, // Will be populated later if needed
        drive_info: None,
        sync_status,
        is_hidden,
        recycle_bin: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_READ_FAULT};

    fn record(name: &str, attrs: u32) -> WIN32_FIND_DATAW {
        let mut data = WIN32_FIND_DATAW {
            dwFileAttributes: attrs,
            ..Default::default()
        };
        for (unit, value) in data.cFileName.iter_mut().zip(name.encode_utf16()) {
            *unit = value;
        }
        data
    }

    #[test]
    fn a_full_batch_and_tail_are_returned_only_at_normal_end() {
        for end in [ERROR_NO_MORE_FILES, ERROR_READ_FAULT, ERROR_FILE_NOT_FOUND] {
            let mut remaining = BATCH_SIZE;
            let result = collect_batches(
                Path::new("folder"),
                false,
                false,
                record("first", 0),
                |data| {
                    if remaining == 0 {
                        return Err(windows::core::Error::from_hresult(end.to_hresult()));
                    }
                    remaining -= 1;
                    *data = record(&format!("file{remaining}"), 0);
                    Ok(())
                },
            );
            assert_eq!(remaining, 0);
            if end == ERROR_NO_MORE_FILES {
                let batches = result.unwrap();
                assert_eq!(batches.len(), 2);
                assert_eq!(batches[0].len(), BATCH_SIZE);
                assert_eq!(batches[1].len(), 1);
                assert_eq!(batches[1][0].name, "file0");
            } else {
                assert!(result.is_err());
            }
        }
    }

    #[test]
    fn errors_after_filtered_records_are_not_empty_listings() {
        for data in [
            record(".", 0),
            record("..", 0),
            record("hidden", FILE_ATTRIBUTE_HIDDEN.0),
        ] {
            for end in [ERROR_NO_MORE_FILES, ERROR_READ_FAULT] {
                let result = collect_batches(Path::new("folder"), false, false, data, |_| {
                    Err(windows::core::Error::from_hresult(end.to_hresult()))
                });
                if end == ERROR_NO_MORE_FILES {
                    assert!(result.unwrap().is_empty());
                } else {
                    assert!(result.is_err());
                }
            }
        }
    }

    #[test]
    fn both_hdd_readers_keep_the_same_visible_entries() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("file.txt"), b"data").unwrap();
        std::fs::write(root.path().join("desktop.ini"), b"ignored").unwrap();
        let flat = read_directory_hdd_optimized(root.path(), false, false).unwrap();
        let batches = read_directory_hdd_batched(root.path(), false, false).unwrap();
        assert_eq!(batches.len(), 1);
        for entries in [&flat, &batches[0]] {
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].name, "file.txt");
            assert_eq!(entries[0].size, 4);
        }
    }
}
