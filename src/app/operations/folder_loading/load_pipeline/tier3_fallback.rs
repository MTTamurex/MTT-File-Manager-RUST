use super::{batches::Batches, Load};
use crate::app::state::{FolderLoadError, FolderLoadErrorKind};
use crate::infrastructure::onedrive;
use crate::infrastructure::windows::directory_entry_filter::should_include_directory_entry;
use crate::infrastructure::windows::FindHandle;
use std::io::ErrorKind;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES, ERROR_PATH_NOT_FOUND,
};
use windows::Win32::Storage::FileSystem::{FindFirstFileW, WIN32_FIND_DATAW};

fn classify_directory_error(path: PathBuf, error: windows::core::Error) -> FolderLoadError {
    let code = error.code();
    if code == ERROR_ACCESS_DENIED.to_hresult() {
        FolderLoadError::access_denied(path)
    } else if code == ERROR_PATH_NOT_FOUND.to_hresult() || code == ERROR_FILE_NOT_FOUND.to_hresult()
    {
        FolderLoadError::not_found(path)
    } else {
        FolderLoadError::other(path, error.to_string())
    }
}

fn report_failure(load: &Load<'_>, failure: FolderLoadError) {
    if load.active() {
        let _ = load
            .job
            .folder_load_failure_sender
            .send((load.job.my_gen, failure));
        load.job.ctx.request_repaint();
    }
}

pub(super) fn finish_onedrive(
    load: &Load<'_>,
    result: onedrive::IoTimeoutResult<onedrive::DirectoryEntries>,
) {
    use onedrive::IoTimeoutResult;
    if !load.active() {
        return;
    }
    let kind = match result {
        IoTimeoutResult::Ok(entries) => return send_onedrive_entries(load, entries),
        IoTimeoutResult::Timeout => ErrorKind::TimedOut,
        IoTimeoutResult::Err(kind) => kind,
    };
    let path = load.path.clone();
    let failure = match kind {
        ErrorKind::NotFound => FolderLoadError::not_found(path),
        // The regular access-denied constructor reopens the folder for a
        // grant target. That I/O would be outside the cloud timeout.
        ErrorKind::PermissionDenied => FolderLoadError {
            path,
            kind: FolderLoadErrorKind::AccessDenied,
            message: None,
            grant_target: None,
        },
        _ => FolderLoadError::other(path, format!("Cloud directory enumeration failed: {kind}")),
    };
    report_failure(load, failure);
}

pub(super) fn send_onedrive_entries(load: &Load<'_>, mut entries: onedrive::DirectoryEntries) {
    entries.retain(|(name, attrs, ..)| {
        load.active() && should_include_directory_entry(name, *attrs, load.job.show_hidden)
    });
    let mut batches = Batches::disk(load, Some(entries.len()));
    for (filename, attrs, size, modified, created) in entries {
        if !load.active() {
            return;
        }
        if !batches.push_disk_entry(filename, attrs, size, modified, created, true) {
            return;
        }
    }
    batches.finish();
}

pub(super) fn run_tier3_fallback(load: &Load<'_>, is_onedrive: bool) {
    let base_path = load.path.to_string_lossy();
    if is_onedrive {
        // Use timeout-protected directory reading for OneDrive.
        log::debug!(
            "[FOLDER-LOADING] Using timeout-protected directory enumeration for cloud sync path: {:?}",
            base_path
        );
        let onedrive_enum_start = std::time::Instant::now();
        // The provider already tried the compatible FindFirstFileW open
        // inside the timeout. Never restart an interrupted scan outside it.
        let result = onedrive::onedrive_read_directory(&load.path);
        if let onedrive::IoTimeoutResult::Ok(entries) = &result {
            log::debug!(
                "[PERF] OneDrive enum complete: {:?} items={} elapsed={}ms",
                base_path,
                entries.len(),
                onedrive_enum_start.elapsed().as_millis()
            );
        }
        return finish_onedrive(load, result);
    }

    // Standard FindFirstFileW for non-cloud paths.
    let search_path = if base_path.ends_with('\\') {
        format!("{}*", base_path)
    } else {
        format!("{}\\*", base_path)
    };
    let wide_path: Vec<u16> = search_path
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut find_data = WIN32_FIND_DATAW::default();
    let mut batches = Batches::disk(load, None);

    let end = unsafe {
        // SAFETY: `wide_path` is a null-terminated UTF-16 string buffer.
        match FindFirstFileW(PCWSTR(wide_path.as_ptr()), &mut find_data) {
            Ok(handle) => {
                let handle = FindHandle::new(handle);
                loop {
                    if !load.active() {
                        break None;
                    }

                    let len = find_data
                        .cFileName
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(find_data.cFileName.len());
                    let filename = std::ffi::OsString::from_wide(&find_data.cFileName[0..len])
                        .to_string_lossy()
                        .into_owned();

                    if filename != "." && filename != ".." {
                        let attrs = find_data.dwFileAttributes;
                        if should_include_directory_entry(&filename, attrs, load.job.show_hidden) {
                            let size = ((find_data.nFileSizeHigh as u64) << 32)
                                | (find_data.nFileSizeLow as u64);

                            let ft = find_data.ftLastWriteTime;
                            let windows_ticks =
                                ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
                            let modified = if windows_ticks > 116444736000000000 {
                                (windows_ticks - 116444736000000000) / 10_000_000
                            } else {
                                0
                            };

                            let ft_created = find_data.ftCreationTime;
                            let created_ticks = ((ft_created.dwHighDateTime as u64) << 32)
                                | (ft_created.dwLowDateTime as u64);
                            let created = if created_ticks > 116444736000000000 {
                                Some((created_ticks - 116444736000000000) / 10_000_000)
                                    .filter(|&c| c > 0)
                            } else {
                                None
                            };

                            if !batches.push_disk_entry(
                                filename,
                                attrs,
                                size,
                                modified,
                                created,
                                is_onedrive,
                            ) {
                                break None;
                            }
                        }
                    }

                    if let Err(error) = handle.next(&mut find_data) {
                        break Some(error);
                    }
                }
            }
            Err(error) => {
                let base_path_buf = load.path.clone();
                let failure = if crate::infrastructure::windows::bitlocker::is_locked_volume_error(
                    error.code(),
                ) {
                    FolderLoadError::locked_volume(base_path_buf)
                } else if error.code() == ERROR_ACCESS_DENIED.to_hresult() {
                    FolderLoadError::access_denied(base_path_buf)
                } else if !crate::infrastructure::onedrive::fast_is_dir(&base_path_buf) {
                    log::warn!(
                        "[FOLDER-LOADING] Directory vanished during load: {:?}",
                        base_path_buf
                    );
                    FolderLoadError::not_found(base_path_buf)
                } else {
                    let failure = classify_directory_error(base_path_buf, error);
                    log::warn!(
                        "[FOLDER-LOADING] Directory enumeration failed: kind={:?} path={} message={:?}",
                        failure.kind,
                        failure.path.display(),
                        failure.message
                    );
                    failure
                };
                report_failure(load, failure);
                return;
            }
        }
    };
    if let Some(error) = end {
        finish_win32(load, batches, error);
    }
}

pub(super) fn finish_win32(load: &Load<'_>, batches: Batches<'_>, end: windows::core::Error) {
    if !load.active() {
        return;
    }
    // Only a clean end of enumeration can flush the tail, publish the
    // listing and acknowledge the dirty version.
    if end.code() != ERROR_NO_MORE_FILES.to_hresult() {
        report_failure(load, classify_directory_error(load.path.clone(), end));
        return;
    }
    log::debug!(
        "[PERF] Folder scan complete: {:?} took {:.2}s",
        load.job.current_path,
        load.scan_start.elapsed().as_secs_f64()
    );
    batches.finish();
}
