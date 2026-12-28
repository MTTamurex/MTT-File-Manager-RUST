use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::Path;
use windows::Win32::Foundation::WIN32_ERROR;
use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;

use super::{DirectoryEntries, IoTimeoutResult};
use crate::infrastructure::windows::{has_next_file, FindHandle};

fn directory_result(
    result: windows::core::Result<DirectoryEntries>,
) -> IoTimeoutResult<DirectoryEntries> {
    match result {
        Ok(entries) => IoTimeoutResult::Ok(entries),
        Err(error) => {
            let kind = WIN32_ERROR::from_error(&error)
                .map(|code| std::io::Error::from_raw_os_error(code.0 as i32).kind())
                .unwrap_or(std::io::ErrorKind::Other);
            IoTimeoutResult::Err(kind)
        }
    }
}

pub(super) fn read_directory_with_timeout(
    path: &Path,
    timeout_ms: u64,
) -> IoTimeoutResult<DirectoryEntries> {
    if !super::is_cloud_sync_path(path) {
        return directory_result(read_directory_internal(path));
    }

    let effective_timeout = if super::is_app_minimized() {
        timeout_ms / 2
    } else {
        timeout_ms
    };
    super::timeout_ops::run_onedrive_timeout_operation(
        path,
        effective_timeout,
        5,
        "read_directory()",
        move |path_buf| directory_result(read_directory_internal(&path_buf)),
    )
}

pub(super) fn onedrive_read_directory(path: &Path) -> IoTimeoutResult<DirectoryEntries> {
    read_directory_with_timeout(path, super::ONEDRIVE_DIR_ENUM_TIMEOUT_MS)
}

fn read_directory_internal(path: &Path) -> windows::core::Result<DirectoryEntries> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        FindExInfoBasic, FindExInfoStandard, FindExSearchNameMatch, FindFirstFileExW,
        FindFirstFileW, FIND_FIRST_EX_FLAGS, FIND_FIRST_EX_LARGE_FETCH,
    };

    let search_path = if path.to_string_lossy().ends_with('\\') {
        format!("{}*", path.display())
    } else {
        format!("{}\\*", path.display())
    };

    let wide_path: Vec<u16> = search_path
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut find_data = WIN32_FIND_DATAW::default();

    let handle = unsafe {
        // Fast path: Explorer-like enumeration flags to reduce OneDrive overhead.
        // Fallback to standard Win32 call for compatibility.
        let handle = match FindFirstFileExW(
            PCWSTR(wide_path.as_ptr()),
            FindExInfoBasic,
            &mut find_data as *mut _ as *mut std::ffi::c_void,
            FindExSearchNameMatch,
            Some(std::ptr::null_mut()),
            FIND_FIRST_EX_LARGE_FETCH,
        ) {
            Ok(h) => h,
            Err(_) => match FindFirstFileExW(
                PCWSTR(wide_path.as_ptr()),
                FindExInfoStandard,
                &mut find_data as *mut _ as *mut std::ffi::c_void,
                FindExSearchNameMatch,
                Some(std::ptr::null_mut()),
                FIND_FIRST_EX_FLAGS(0),
            ) {
                Ok(h) => h,
                Err(_) => FindFirstFileW(PCWSTR(wide_path.as_ptr()), &mut find_data)?,
            },
        };
        FindHandle::new(handle)
    };
    collect_entries(find_data, |data| handle.next(data))
}

fn collect_entries(
    mut find_data: WIN32_FIND_DATAW,
    mut next: impl FnMut(&mut WIN32_FIND_DATAW) -> windows::core::Result<()>,
) -> windows::core::Result<DirectoryEntries> {
    let mut entries = Vec::new();
    loop {
        let len = find_data
            .cFileName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(find_data.cFileName.len());
        let filename = OsString::from_wide(&find_data.cFileName[0..len])
            .to_string_lossy()
            .into_owned();

        if filename != "." && filename != ".." {
            let attrs = find_data.dwFileAttributes;
            let is_dir = (attrs & 0x10) != 0;

            let size = if is_dir {
                0
            } else {
                ((find_data.nFileSizeHigh as u64) << 32) | (find_data.nFileSizeLow as u64)
            };

            let ft = find_data.ftLastWriteTime;
            let windows_ticks = ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
            let modified = if windows_ticks > 116444736000000000 {
                (windows_ticks - 116444736000000000) / 10_000_000
            } else {
                0
            };

            let ft = find_data.ftCreationTime;
            let created_ticks = ((ft.dwHighDateTime as u64) << 32) | u64::from(ft.dwLowDateTime);
            let created = created_ticks
                .checked_sub(116444736000000000)
                .map(|ticks| ticks / 10_000_000)
                .filter(|&seconds| seconds > 0);
            entries.push((filename, attrs, size, modified, created));
        }

        if !has_next_file(next(&mut find_data))? {
            return Ok(entries);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_NO_MORE_FILES, ERROR_READ_FAULT};

    #[test]
    fn partial_cloud_listing_never_reaches_the_timeout_caller() {
        for end in [ERROR_ACCESS_DENIED, ERROR_READ_FAULT, ERROR_NO_MORE_FILES] {
            let mut first = WIN32_FIND_DATAW::default();
            first.cFileName[0] = b'a' as u16;
            let mut calls = 0;
            let result = directory_result(collect_entries(first, |data| {
                calls += 1;
                match calls {
                    1 => {
                        data.cFileName[0] = b'.' as u16;
                        Ok(())
                    }
                    2 => Err(windows::core::Error::from_hresult(end.to_hresult())),
                    _ => panic!("read after terminal status"),
                }
            }));
            assert_eq!(calls, 2);
            if end == ERROR_NO_MORE_FILES {
                assert_eq!(
                    result,
                    IoTimeoutResult::Ok(vec![("a".into(), 0, 0, 0, None)])
                );
            } else {
                let kind = std::io::Error::from_raw_os_error(end.0 as i32).kind();
                assert_eq!(result, IoTimeoutResult::Err(kind));
            }
        }
    }

    #[test]
    fn directory_enumeration_preserves_creation_dates_for_files_and_folders() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("file.txt"), b"data").unwrap();
        std::fs::create_dir(root.path().join("folder")).unwrap();
        let entries = read_directory_internal(root.path()).unwrap();
        assert_eq!(entries.len(), 2);
        for (name, _, _, _, created) in entries {
            let expected = std::fs::metadata(root.path().join(name))
                .unwrap()
                .created()
                .unwrap()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs();
            assert_eq!(created, Some(expected));
        }
    }
}
