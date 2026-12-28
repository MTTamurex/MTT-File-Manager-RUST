mod write_tracking;

pub use write_tracking::{
    clear_write_activity_after_completed_file_operation, clear_write_activity_for_path,
    clear_write_activity_for_paths, covers_completed_write, mark_recent_write_activity,
    mark_recent_write_activity_at, WriteCompletion,
};
use write_tracking::{is_stable_enough_with_duration, recent_write_activity_baseline};

use std::fs::File;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::Path;
use std::time::{Duration, SystemTime};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FileIoPriorityHintInfo, SetFileInformationByHandle, FILE_FLAG_RANDOM_ACCESS,
    FILE_FLAG_SEQUENTIAL_SCAN, FILE_GENERIC_READ, FILE_IO_PRIORITY_HINT_INFO, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, PRIORITY_HINT,
};

pub fn open_sequential(path: &Path) -> std::io::Result<File> {
    let wide_path: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    // FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE:
    // Coexist with other processes that have the file open for writing
    // (e.g., browsers downloading, apps saving). Without SHARE_WRITE,
    // our read can interrupt/block an active download.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide_path.as_ptr()),
            FILE_GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_SEQUENTIAL_SCAN,
            None,
        )
    };

    match handle {
        Ok(h) if h != INVALID_HANDLE_VALUE => Ok(unsafe { File::from_raw_handle(h.0) }),
        Ok(_) => Err(std::io::Error::last_os_error()),
        Err(e) => Err(std::io::Error::other(e.to_string())),
    }
}

pub fn open_random_access(path: &Path) -> std::io::Result<File> {
    let wide_path: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide_path.as_ptr()),
            FILE_GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_RANDOM_ACCESS,
            None,
        )
    };

    match handle {
        Ok(h) if h != INVALID_HANDLE_VALUE => Ok(unsafe { File::from_raw_handle(h.0) }),
        Ok(_) => Err(std::io::Error::last_os_error()),
        Err(e) => Err(std::io::Error::other(e.to_string())),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileIoPriority {
    VeryLow = 0,
    Low = 1,
    Normal = 2,
}

pub fn set_file_io_priority<F: AsRawHandle>(
    file: &F,
    priority: FileIoPriority,
) -> std::io::Result<()> {
    let handle = HANDLE(file.as_raw_handle());
    let hint = FILE_IO_PRIORITY_HINT_INFO {
        PriorityHint: PRIORITY_HINT(priority as i32),
    };

    let result = unsafe {
        SetFileInformationByHandle(
            handle,
            FileIoPriorityHintInfo,
            &hint as *const _ as *const std::ffi::c_void,
            std::mem::size_of::<FILE_IO_PRIORITY_HINT_INFO>() as u32,
        )
    };

    if result.is_ok() {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

pub fn open_sequential_low_priority(path: &Path) -> std::io::Result<File> {
    let file = open_sequential(path)?;
    let _ = set_file_io_priority(&file, FileIoPriority::Low);
    Ok(file)
}

pub fn open_sequential_background(path: &Path) -> std::io::Result<File> {
    let file = open_sequential(path)?;
    let _ = set_file_io_priority(&file, FileIoPriority::VeryLow);
    Ok(file)
}

/// Known extensions for incomplete download files.
///
/// Browsers and download managers write to these temp files while downloading.
/// Reading them for thumbnail extraction can corrupt the download or cause
/// sharing violations that interrupt the transfer.
const INCOMPLETE_DOWNLOAD_EXTENSIONS: &[&str] = &[
    "crdownload", // Chrome / Chromium / Edge
    "part",       // Firefox
    "download",   // Safari / older Firefox
    "partial",    // Internet Explorer / Wget
    "tmp",        // Generic temp (various apps)
    "opdownload", // Opera
    "crswap",     // Chrome swap file
];

/// UI-thread fast guard window.
///
/// Keeps short-term protection right after MODIFY events, while avoiding long
/// post-download delays from fixed multi-minute cooldowns.
const FAST_RECENT_GUARD_SECS: u64 = 5;

/// Reduced stability window when the watcher has observed live write events.
///
/// The file system watcher (notify/ReadDirectoryChangesW) fires a Modify event
/// for every block qBittorrent (or any other writer) commits.  When those events
/// are the baseline, 3 s of silence reliably signals that writing has stopped.
const STABLE_AFTER_ACTIVITY_SECS: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileReadSafety {
    Safe,
    IncompleteDownload,
    WriteLocked,
    RecentlyChanging,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStabilitySnapshot {
    len: u64,
    modified: SystemTime,
}

/// Returns `true` if the file extension indicates an incomplete download.
///
/// Covers Chrome (.crdownload), Firefox (.part), Safari (.download),
/// Opera (.opdownload), IE (.partial), and generic temp files (.tmp).
pub fn is_incomplete_download(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| {
            let lower = ext.to_ascii_lowercase();
            INCOMPLETE_DOWNLOAD_EXTENSIONS.contains(&lower.as_str())
        })
        .unwrap_or(false)
}

/// Returns `true` if another process currently holds the file open for WRITING.
///
/// Attempts `CreateFileW` with `GENERIC_READ` but WITHOUT `FILE_SHARE_WRITE`.
/// If this fails with `ERROR_SHARING_VIOLATION`, another process has the file
/// open for writing (e.g., an active download, encoding, save operation).
///
/// Cheap probe (~5µs on NVMe, single syscall, no I/O). The handle is closed
/// immediately if the open succeeds.
pub fn is_file_locked_for_write(path: &Path) -> bool {
    use windows::Win32::Foundation::CloseHandle;

    let wide_path: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    // Try to open with READ access, sharing only READ (not WRITE).
    // If another process has the file open for WRITE, this will fail
    // with ERROR_SHARING_VIOLATION (0x20).
    let result = unsafe {
        CreateFileW(
            PCWSTR(wide_path.as_ptr()),
            FILE_GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_DELETE, // deliberately NO FILE_SHARE_WRITE
            None,
            OPEN_EXISTING,
            windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    };

    match result {
        Ok(handle) => {
            // File is NOT locked for write — close the probe handle immediately
            let _ = unsafe { CloseHandle(handle) };
            false
        }
        Err(_) => {
            // ERROR_SHARING_VIOLATION or other error → treat as locked
            true
        }
    }
}

/// Remaining watcher guard, without opening the file on the UI thread.
pub(crate) fn recent_write_delay(path: &Path) -> Option<Duration> {
    let baseline = recent_write_activity_baseline(path)?;
    Duration::from_secs(FAST_RECENT_GUARD_SECS)
        .checked_sub(baseline.elapsed())
        .filter(|delay| !delay.is_zero())
}

/// Delayed watcher events can outlive the short read guard. A completed
/// copy, on the other hand, has already retired its write activity.
#[cfg(feature = "notify-watcher")]
pub(crate) fn has_watched_ts_write(path: &Path) -> bool {
    super::mpeg_ts::has_ts_extension(path) && recent_write_activity_baseline(path).is_some()
}

fn read_stability_snapshot(path: &Path) -> Option<FileStabilitySnapshot> {
    let metadata = std::fs::metadata(path).ok()?;
    let modified = metadata.modified().ok()?;
    Some(FileStabilitySnapshot {
        len: metadata.len(),
        modified,
    })
}

/// Classify whether a file is currently safe to read for expensive media probes
/// (thumbnail extraction, metadata via COM/MF).
///
/// Worker-thread usage only: may perform lock probe and short sleep for
/// stability verification on recently modified media files.
///
/// # Ordering rationale
///
/// The lock probe (`is_file_locked_for_write`) opens the file **without**
/// `FILE_SHARE_WRITE`.  While that handle is alive, any concurrent `WriteFile`
/// from the writing process (e.g. qBittorrent) receives `ERROR_SHARING_VIOLATION`
/// and may abort the transfer.  Therefore the probe must **never** run when the
/// watcher has already established that the file is actively being written.
///
/// New order:
///   1. Extension blacklist (zero cost, no handle).
///   2. Watcher-event activity check.
///      • If activity is present → pure mtime/size stability via `std::fs::metadata`.
///
///        (always uses share-all flags; safe for active writers).  The stability
///        window is `STABLE_AFTER_ACTIVITY_SECS` (3 s).
///      • If no activity at all → the lock probe runs as a last-resort fallback to
///        catch external writers whose `Create` event we may have missed (e.g. the
///        file existed before the watcher started).  This path is narrow: any file
///        touched after the watcher started will be in the activity cache.
#[allow(clippy::doc_lazy_continuation, clippy::doc_overindented_list_items)]
pub fn classify_file_read_safety(path: &Path) -> FileReadSafety {
    if is_incomplete_download(path) {
        return FileReadSafety::IncompleteDownload;
    }

    if let Some(recent_write_baseline) = recent_write_activity_baseline(path) {
        // Watcher (or recent mtime) has observed write activity on this file.
        // Use only std::fs::metadata-based stability (share-all, never hostile to
        // active writers) — do NOT call is_file_locked_for_write here.
        let snapshot = match read_stability_snapshot(path) {
            Some(v) => v,
            None => return FileReadSafety::RecentlyChanging,
        };

        // Watcher activity is the only baseline here. Do not use mtime recency
        // as a write signal: copied media often has fresh mtimes after restart.
        if !is_stable_enough_with_duration(
            path,
            snapshot,
            recent_write_baseline,
            STABLE_AFTER_ACTIVITY_SECS,
        ) {
            return FileReadSafety::RecentlyChanging;
        }

        return FileReadSafety::Safe;
    }

    if covers_completed_write(path) {
        return FileReadSafety::Safe;
    }

    // No watcher activity observed for this path.  Run the lock probe as a
    // last-resort to catch writers whose Create/Modify events we missed (e.g.
    // file was being written before the watcher started watching this folder).
    // This path will NOT be hit for any active qBittorrent download because
    // qBittorrent always triggers at least a Create event when it first writes
    // to the file, which populates the activity cache.
    if is_file_locked_for_write(path) {
        return FileReadSafety::WriteLocked;
    }

    FileReadSafety::Safe
}

/// Combined check: returns `true` if the file should NOT be processed for
/// thumbnail extraction because it is an incomplete download or is actively
/// being written to by another process.
///
/// Three layers of defense:
/// 1. **Extension check**: `.crdownload`, `.part`, etc. (instant, zero cost)
/// 2. **Write-lock probe**: Detects another process holding WRITE access (5µs on NVMe,
///    but can take **hundreds of ms on virtual/network drives**). Only safe on worker threads.
/// 3. **Dynamic stability window**: For media files modified recently, we keep
///    per-path state (`len` + `mtime`) across attempts and only allow extraction
///    after a continuous stability period. This avoids race conditions where
///    piece-based writers briefly release file handles between writes.
///
/// **WARNING**: Contains `CreateFileW` probe (layer 2) that can block on
/// network/virtual drives. Use [`is_file_unsafe_to_read_fast`] on the UI thread.
pub fn is_file_unsafe_to_read(path: &Path) -> bool {
    match classify_file_read_safety(path) {
        FileReadSafety::Safe => false,
        FileReadSafety::IncompleteDownload => {
            log::debug!(
                "[FileFlags] Skipping incomplete download: {:?}",
                path.file_name()
            );
            true
        }
        FileReadSafety::WriteLocked => {
            log::debug!(
                "[FileFlags] Skipping file locked for write: {:?}",
                path.file_name()
            );
            true
        }
        FileReadSafety::RecentlyChanging => {
            log::debug!(
                "[FileFlags] Skipping unstable recently-modified media file: {:?}",
                path.file_name()
            );
            true
        }
    }
}

/// Lightweight version of [`is_file_unsafe_to_read`] safe for the UI thread.
///
/// Only performs cheap checks (extension + cached watcher activity), skipping
/// filesystem metadata, the `CreateFileW` write-lock probe, and stability delay
/// which can block on network/virtual drives.
/// This is sufficient for UI-thread decisions (watcher events, metadata requests)
/// because the full check will still be performed on the worker thread before any
/// file I/O occurs.
pub fn is_file_unsafe_to_read_fast(path: &Path) -> bool {
    if is_incomplete_download(path) {
        return true;
    }

    recent_write_delay(path).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn test_open_sequential() {
        let mut fixture = tempfile::NamedTempFile::new().unwrap();
        fixture.write_all(b"MZ").unwrap();
        let result = open_sequential(fixture.path());
        assert!(result.is_ok());

        let mut file = result.unwrap();
        let mut buffer = [0u8; 2];
        assert!(file.read(&mut buffer).is_ok());
        assert_eq!(&buffer, b"MZ");
    }

    #[test]
    fn test_open_random_access() {
        let fixture = tempfile::NamedTempFile::new().unwrap();
        let result = open_random_access(fixture.path());
        assert!(result.is_ok());
    }

    #[test]
    fn fast_read_safety_flags_incomplete_download_extensions() {
        assert!(is_file_unsafe_to_read_fast(Path::new(
            "video.mp4.crdownload"
        )));
    }

    #[test]
    fn fast_read_safety_uses_cached_write_activity() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let path = dir.path().join("video.mp4");

        clear_write_activity_for_path(&path);
        assert!(!is_file_unsafe_to_read_fast(&path));

        mark_recent_write_activity(&path);
        assert!(is_file_unsafe_to_read_fast(&path));

        clear_write_activity_for_path(&path);
    }

    #[test]
    fn fast_read_safety_does_not_probe_recent_media_mtime() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let path = dir.path().join("recent.mp4");
        let mut file = std::fs::File::create(&path).expect("create media file");
        file.write_all(b"not real media").expect("write media file");

        clear_write_activity_for_path(&path);

        assert!(!is_file_unsafe_to_read_fast(&path));
    }

    #[test]
    fn clear_write_activity_for_folder_clears_descendant_activity() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let root = dir.path().join("copied");
        let path = root.join("nested").join("video.mp4");

        mark_recent_write_activity(&path);
        assert!(is_file_unsafe_to_read_fast(&path));

        clear_write_activity_for_path(&root);
        assert!(!is_file_unsafe_to_read_fast(&path));
    }

    #[test]
    fn recent_mtime_without_watcher_event_does_not_block_media() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let root = dir.path().join("copied");
        std::fs::create_dir_all(&root).expect("create copied folder");
        let path = root.join("video.mp4");
        {
            let mut file = std::fs::File::create(&path).expect("create media file");
            file.write_all(b"not real media").expect("write media file");
        }

        assert_eq!(classify_file_read_safety(&path), FileReadSafety::Safe);
    }

    #[test]
    fn completed_copy_root_ignores_delayed_watcher_write_activity() {
        let dir = tempfile::tempdir().expect("create temp dir");
        let root = dir.path().join("copied");
        std::fs::create_dir_all(&root).expect("create copied folder");
        let path = root.join("video.mp4");
        {
            let mut file = std::fs::File::create(&path).expect("create media file");
            file.write_all(b"not real media").expect("write media file");
        }

        clear_write_activity_after_completed_file_operation(&[root]);
        mark_recent_write_activity(&path);

        assert!(!is_file_unsafe_to_read_fast(&path));
        assert_eq!(classify_file_read_safety(&path), FileReadSafety::Safe);
    }
}
