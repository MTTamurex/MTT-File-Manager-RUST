//! `FileEntry` for an arbitrary path, for views that list items from many
//! folders (tag views, folder search results).

use crate::domain::file_entry::FileEntry;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    GetFileAttributesExW, GetFileExInfoStandard, INVALID_FILE_ATTRIBUTES, WIN32_FILE_ATTRIBUTE_DATA,
};

/// Convert a Windows FILETIME (100-nanosecond intervals since 1601-01-01) to
/// Unix seconds. Returns 0 for invalid/zero timestamps.
fn filetime_to_unix_secs(ft: &windows::Win32::Foundation::FILETIME) -> u64 {
    let ticks = ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
    if ticks > 116444736000000000 {
        (ticks - 116444736000000000) / 10_000_000
    } else {
        0
    }
}

/// Builds the entry of one known path from a single `GetFileAttributesExW`
/// call. Returns `None` when the path is gone or hidden and hidden items are
/// not shown.
pub(crate) fn probe_file_entry(path: PathBuf, show_hidden: bool) -> Option<FileEntry> {
    // Use GetFileAttributesExW instead of std::fs::metadata().
    // std::fs::metadata() calls CreateFileW + GetFileInformationByHandle + CloseHandle,
    // which opens a kernel handle per file (security check, share mode check, object
    // allocation/deallocation). On a cold NTFS cache this is 5-15ms per file on HDD.
    //
    // GetFileAttributesExW reads from the directory entry cache in a single kernel
    // call — no handle, no OneDrive file recall, returns in microseconds.
    // It returns WIN32_FILE_ATTRIBUTE_DATA with all fields we need: attributes,
    // file size, and creation/last-write timestamps.
    let path_wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
    let result = unsafe {
        GetFileAttributesExW(
            PCWSTR(path_wide.as_ptr()),
            GetFileExInfoStandard,
            &mut data as *mut _ as *mut std::ffi::c_void,
        )
    };
    if result.is_err() || data.dwFileAttributes == INVALID_FILE_ATTRIBUTES {
        return None;
    }

    let name = path.file_name()?.to_string_lossy().to_string();
    let is_archive = crate::domain::file_entry::is_archive_extension(&name);
    let attrs = data.dwFileAttributes;
    let is_real_dir = (attrs & 0x10) != 0; // FILE_ATTRIBUTE_DIRECTORY
    let is_dir = is_real_dir || is_archive;
    let is_hidden = (attrs & 0x2) != 0;
    if is_hidden && !show_hidden {
        return None;
    }

    let size = if is_real_dir && !is_archive {
        0
    } else {
        ((data.nFileSizeHigh as u64) << 32) | (data.nFileSizeLow as u64)
    };
    let modified = filetime_to_unix_secs(&data.ftLastWriteTime);
    let created = {
        let c = filetime_to_unix_secs(&data.ftCreationTime);
        if c > 0 {
            Some(c)
        } else {
            None
        }
    };
    let is_cloud = crate::infrastructure::onedrive::is_cloud_sync_path(&path);
    let sync_status = if is_cloud {
        crate::infrastructure::onedrive::get_sync_status(attrs, true)
    } else {
        crate::domain::file_entry::SyncStatus::None
    };

    Some(FileEntry {
        path,
        name,
        is_dir,
        size,
        modified,
        created,
        folder_cover: None,
        drive_info: None,
        sync_status,
        is_hidden,
        recycle_bin: None,
    })
}
