//! OneDrive sync status detection utilities.
//!
//! This module provides functions to detect if a path is within a OneDrive
//! folder and to parse file attributes into sync status values.
//!
//! PERFORMANCE CRITICAL: All I/O operations on OneDrive files use timeout-based
//! wrappers to prevent indefinite blocking on cloud-only files.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::domain::file_entry::SyncStatus;
mod attributes;
mod directory_enum;
mod google_drive_shell;
mod google_drive_status;
mod path_detection;
mod pin_state;
mod provider_state;
mod status_cache;
mod timeout_ops;

pub(crate) use google_drive_status::google_drive_status_on_worker;

// Base worker count for timeout-protected OneDrive I/O.
const ONEDRIVE_IO_BASE_WORKERS: usize = 4;
// Temporary overflow workers to avoid starvation when base workers are stuck.
const ONEDRIVE_IO_MAX_OVERFLOW_WORKERS: usize = 24;
// Maximum concurrent timeout requests waiting on results.
const MAX_CONCURRENT_TIMEOUT_THREADS: u64 = 32;

pub const DIRECTORY_CACHE_MAX_AGE_MS: u64 = 2_000;

// Threshold (seconds) after which a worker job is considered "stalled".
// Cloud filter driver I/O for OneDrive cloud-only files can block 30-60s.
const STALL_THRESHOLD_SECS: u64 = 10;

// When this many stall events have been recorded, stop spawning overflow workers
// and reject new jobs that would require overflow. This prevents escalation when
// the cloud filter driver is congested (common cause of system-wide freezes).
const STALL_OVERFLOW_CUTOFF: usize = 4;

// Counter of active timeout threads for monitoring and limiting
static ACTIVE_TIMEOUT_THREADS: AtomicU64 = AtomicU64::new(0);

// Counter of stalled I/O pool workers (job taking > STALL_THRESHOLD).
// A growing count indicates cloud filter driver congestion that can cause
// system-wide unresponsiveness.
static STALLED_IO_WORKERS: AtomicUsize = AtomicUsize::new(0);

// Global flag indicating if app is minimized (for operation cancellation)
static APP_MINIMIZED: AtomicBool = AtomicBool::new(false);

// Timeout configurations
const ONEDRIVE_METADATA_TIMEOUT_MINIMIZED_MS: u64 = 50;

// Cached OneDrive root paths (initialized once at startup)
static ONEDRIVE_ROOTS: OnceLock<Vec<String>> = OnceLock::new();
static ONEDRIVE_IO_POOL: OnceLock<OneDriveIoPool> = OnceLock::new();

type IoJob = Box<dyn FnOnce() + Send + 'static>;

enum IoMessage {
    Job(IoJob),
}

struct OneDriveIoPool {
    sender: Mutex<Option<mpsc::SyncSender<IoMessage>>>,
    receiver: Arc<Mutex<mpsc::Receiver<IoMessage>>>,
    active_workers: Arc<AtomicUsize>,
    overflow_workers: Arc<AtomicUsize>,
    max_overflow_workers: usize,
}

impl OneDriveIoPool {
    fn new(worker_count: usize, max_overflow_workers: usize) -> Self {
        // Keep queue small to avoid long backlogs behind blocked I/O.
        let queue_capacity = worker_count.max(4);
        let (sender, receiver) = mpsc::sync_channel::<IoMessage>(queue_capacity);
        let receiver = Arc::new(Mutex::new(receiver));
        let active_workers = Arc::new(AtomicUsize::new(0));
        let overflow_workers = Arc::new(AtomicUsize::new(0));

        for worker_id in 0..worker_count {
            let receiver_clone = Arc::clone(&receiver);
            let active_workers_clone = Arc::clone(&active_workers);
            let _ = std::thread::Builder::new()
                .name(format!("onedrive-io-{}", worker_id))
                .spawn(move || loop {
                    let recv_result = match receiver_clone.lock() {
                        Ok(rx) => rx.recv(),
                        Err(_) => return,
                    };

                    match recv_result {
                        Ok(IoMessage::Job(job)) => {
                            active_workers_clone.fetch_add(1, Ordering::SeqCst);
                            let job_start = std::time::Instant::now();
                            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                            let elapsed = job_start.elapsed();
                            active_workers_clone.fetch_sub(1, Ordering::SeqCst);
                            if elapsed.as_secs() >= STALL_THRESHOLD_SECS {
                                STALLED_IO_WORKERS.fetch_add(1, Ordering::SeqCst);
                                log::warn!(
                                    "[ONEDRIVE IO-POOL] Base worker {} job took {:.1}s (stall threshold: {}s)",
                                    worker_id, elapsed.as_secs_f64(), STALL_THRESHOLD_SECS
                                );
                            } else {
                                // Successful fast completion: decay the stall counter so the
                                // pool can recover after a transient congestion episode.
                                let _ = STALLED_IO_WORKERS.try_update(
                                    Ordering::AcqRel,
                                    Ordering::Acquire,
                                    |v| if v > 0 { Some(v - 1) } else { None },
                                );
                            }
                        }
                        Err(_) => break,
                    }
                });
        }

        Self {
            sender: Mutex::new(Some(sender)),
            receiver,
            active_workers,
            overflow_workers,
            max_overflow_workers,
        }
    }

    fn execute<F>(&self, job: F) -> bool
    where
        F: FnOnce() + Send + 'static,
    {
        // RATE LIMITING: When too many stall events have accumulated,
        // the cloud filter driver is likely congested. Reject overflow
        // requests to avoid piling more threads into the blocked driver.
        let stalled = STALLED_IO_WORKERS.load(Ordering::Acquire);

        let sender = match self.sender.lock() {
            Ok(guard) => guard.clone(),
            Err(_) => return false,
        };

        let Some(sender) = sender else {
            return false;
        };

        let queued = match sender.try_send(IoMessage::Job(Box::new(job))) {
            Ok(()) => true,
            Err(mpsc::TrySendError::Full(IoMessage::Job(job))) => {
                if stalled >= STALL_OVERFLOW_CUTOFF {
                    log::warn!(
                        "[ONEDRIVE IO-POOL] Rejecting overflow job: {} stall events (cutoff: {})",
                        stalled,
                        STALL_OVERFLOW_CUTOFF
                    );
                    return false;
                }
                // Queue is full while workers are likely blocked.
                // Run job directly on an overflow worker to keep progress.
                return self.try_spawn_overflow_worker_with_job(job);
            }
            Err(mpsc::TrySendError::Disconnected(_)) => return false,
        };

        if queued {
            let base_saturated =
                self.active_workers.load(Ordering::Acquire) >= ONEDRIVE_IO_BASE_WORKERS;
            if base_saturated && stalled < STALL_OVERFLOW_CUTOFF {
                let _ = self.try_spawn_overflow_worker();
            }
        }

        true
    }

    fn shutdown(&self) {
        if let Ok(mut sender) = self.sender.lock() {
            sender.take();
        }
    }

    fn try_acquire_overflow_slot(&self) -> bool {
        self.overflow_workers
            .try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                if current < self.max_overflow_workers {
                    Some(current + 1)
                } else {
                    None
                }
            })
            .is_ok()
    }

    fn try_spawn_overflow_worker(&self) -> bool {
        if !self.try_acquire_overflow_slot() {
            return false;
        }

        let receiver = Arc::clone(&self.receiver);
        let active_workers = Arc::clone(&self.active_workers);
        let overflow_workers = Arc::clone(&self.overflow_workers);

        let spawn_result = std::thread::Builder::new()
            .name("onedrive-io-overflow".to_string())
            .spawn(move || {
                let recv_result = match receiver.lock() {
                    Ok(rx) => rx.recv_timeout(Duration::from_millis(10)),
                    Err(_) => Err(mpsc::RecvTimeoutError::Disconnected),
                };

                if let Ok(IoMessage::Job(job)) = recv_result {
                    active_workers.fetch_add(1, Ordering::SeqCst);
                    let job_start = std::time::Instant::now();
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                    let elapsed = job_start.elapsed();
                    active_workers.fetch_sub(1, Ordering::SeqCst);
                    if elapsed.as_secs() >= STALL_THRESHOLD_SECS {
                        STALLED_IO_WORKERS.fetch_add(1, Ordering::SeqCst);
                        log::warn!(
                            "[ONEDRIVE IO-POOL] Overflow worker job took {:.1}s — possible cloud filter stall",
                            elapsed.as_secs_f64()
                        );
                    }
                }

                overflow_workers.fetch_sub(1, Ordering::SeqCst);
            });

        if spawn_result.is_err() {
            self.overflow_workers.fetch_sub(1, Ordering::SeqCst);
            return false;
        }

        true
    }

    fn try_spawn_overflow_worker_with_job(&self, job: IoJob) -> bool {
        if !self.try_acquire_overflow_slot() {
            return false;
        }

        let active_workers = Arc::clone(&self.active_workers);
        let overflow_workers = Arc::clone(&self.overflow_workers);

        let spawn_result = std::thread::Builder::new()
            .name("onedrive-io-overflow-direct".to_string())
            .spawn(move || {
                active_workers.fetch_add(1, Ordering::SeqCst);
                let job_start = std::time::Instant::now();
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                let elapsed = job_start.elapsed();
                active_workers.fetch_sub(1, Ordering::SeqCst);
                overflow_workers.fetch_sub(1, Ordering::SeqCst);
                if elapsed.as_secs() >= STALL_THRESHOLD_SECS {
                    STALLED_IO_WORKERS.fetch_add(1, Ordering::SeqCst);
                    log::warn!(
                        "[ONEDRIVE IO-POOL] Overflow-direct worker job took {:.1}s — possible cloud filter stall",
                        elapsed.as_secs_f64()
                    );
                }
            });

        if spawn_result.is_err() {
            self.overflow_workers.fetch_sub(1, Ordering::SeqCst);
            return false;
        }

        true
    }
}

fn onedrive_io_pool() -> &'static OneDriveIoPool {
    ONEDRIVE_IO_POOL.get_or_init(|| {
        OneDriveIoPool::new(ONEDRIVE_IO_BASE_WORKERS, ONEDRIVE_IO_MAX_OVERFLOW_WORKERS)
    })
}

/// Execute a job on the OneDrive I/O pool.
///
/// This is the safe entry point for any I/O operation that might block on the
/// cloud filter driver. The pool has a bounded number of workers (4 base + 24 overflow),
/// preventing unbounded thread creation.
///
/// Returns `true` if the job was accepted, `false` if the pool is saturated.
pub fn onedrive_io_pool_execute<F>(job: F) -> bool
where
    F: FnOnce() + Send + 'static,
{
    onedrive_io_pool().execute(job)
}

pub fn shutdown_onedrive_io_pool() {
    if let Some(pool) = ONEDRIVE_IO_POOL.get() {
        pool.shutdown();
    }
}

/// Set the minimized state of the application.
/// When minimized, timeout operations are cancelled more aggressively.
pub fn set_app_minimized(minimized: bool) {
    APP_MINIMIZED.store(minimized, Ordering::SeqCst);
    log::debug!(
        "[ONEDRIVE LIFECYCLE] App minimized state changed: {}",
        minimized
    );
    if minimized {
        log::debug!(
            "[ONEDRIVE LIFECYCLE] Active timeout threads at minimize: {}",
            ACTIVE_TIMEOUT_THREADS.load(Ordering::SeqCst)
        );
    }
}

/// Check if the application is currently minimized
pub fn is_app_minimized() -> bool {
    APP_MINIMIZED.load(Ordering::SeqCst)
}

/// Get the current count of active timeout threads (for monitoring)
pub fn get_active_timeout_threads() -> u64 {
    ACTIVE_TIMEOUT_THREADS.load(Ordering::SeqCst)
}

/// Get the current congestion score of stalled I/O pool workers (job > 10s).
/// The counter increments on stalls and decays on fast completions,
/// so it reflects active congestion rather than a cumulative total.
pub fn get_stalled_io_workers() -> usize {
    STALLED_IO_WORKERS.load(Ordering::SeqCst)
}

// NOTE: Cloud attribute detection is NOT cached per drive letter.
// Different paths on the same drive can have different cloud attributes
// (e.g., C:\Users\Docs = no cloud, C:\Users\OneDrive = cloud).
// GetFileAttributesW is a fast cached filesystem call, no disk I/O.

// Windows file attribute constants for cloud files (undocumented but well-known)
const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x00400000;
const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x00040000; // File is being synced
const FILE_ATTRIBUTE_PINNED: u32 = 0x00080000;
const FILE_ATTRIBUTE_UNPINNED: u32 = 0x00100000; // "Free up space" intent (dehydration pending)
const FILE_ATTRIBUTE_OFFLINE: u32 = 0x00001000;

/// Timeout for metadata operations on OneDrive files (milliseconds)
const ONEDRIVE_METADATA_TIMEOUT_MS: u64 = 100;
/// Timeout for exists check on OneDrive files (milliseconds)
const ONEDRIVE_EXISTS_TIMEOUT_MS: u64 = 50;
/// Timeout for directory enumeration on OneDrive (milliseconds) - CRITICAL
/// FindFirstFileW can block for 30-60s on OneDrive folders with cloud-only files
const ONEDRIVE_DIR_ENUM_TIMEOUT_MS: u64 = 5000;

/// Returns true if the attribute set contains any Cloud Files flags (OneDrive, iCloud, etc).
/// This acts as a fallback when the path-based detection fails (e.g., alternate mount points).
pub fn has_cloud_attributes(attrs: u32) -> bool {
    attributes::has_cloud_attributes(attrs)
}

/// Initialize OneDrive root paths from environment variables.
/// Should be called once at application startup.
pub fn init_onedrive_paths() {
    path_detection::init_onedrive_paths();
}

/// Check if a path is within a OneDrive folder.
/// Uses cached roots from environment variables.
pub fn is_onedrive_path(path: &Path) -> bool {
    path_detection::is_onedrive_path(path)
}

/// Check if a path is within a Windows Cloud Files sync root.
///
/// Includes OneDrive, Proton Drive, and other providers registered in
/// Explorer's SyncRootManager. Pure string comparison after startup.
pub fn is_cloud_sync_path(path: &Path) -> bool {
    path_detection::is_cloud_sync_path(path)
}

pub fn refresh_cloud_sync_roots_from_paths<I, S>(paths: I)
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    path_detection::refresh_cloud_sync_roots_from_paths(paths);
}

pub fn refresh_google_drive_roots_from_paths<I, S>(paths: I)
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    path_detection::refresh_google_drive_roots_from_paths(paths);
}

/// Check if a path is inside a Google Drive for Desktop root (DriveFS virtual
/// drive or a mirrored folder reached through one of its `.lnk` shortcuts).
///
/// Google Drive does not register with Explorer's SyncRootManager and does not
/// use the Windows Cloud Files API, so `attrib`-based pin operations never
/// apply to these paths.
pub fn is_google_drive_sync_path(path: &Path) -> bool {
    path_detection::is_google_drive_sync_path(path)
}

/// True when the path belongs to a Windows Cloud Files (CfAPI) provider
/// (OneDrive, Proton Drive, etc.) — the paths that react to `attrib +P/-U`
/// pin-state operations. Google Drive roots are excluded.
pub fn is_cloud_files_pin_capable_path(path: &Path) -> bool {
    is_cloud_sync_path(path) && !is_google_drive_sync_path(path)
}

/// Returns true if `path` is a direct child of a OneDrive root or the user
/// profile directory (Documents, Pictures, Desktop, Downloads, etc.).
/// Pure string comparison — no I/O.
pub fn is_special_icon_folder(path: &Path) -> bool {
    path_detection::is_special_icon_folder(path)
}

/// Returns a translated display name for a known special folder, or `None`.
pub fn special_folder_display_name(path: &Path) -> Option<String> {
    path_detection::special_folder_display_name(path)
}

/// Returns the key ("desktop", "documents", "onedrive", ...) of a known special folder.
pub fn special_folder_key(path: &Path) -> Option<&'static str> {
    path_detection::special_folder_key(path)
}

/// Returns the resolved paths of known special folders (Documents, Pictures, etc.).
/// Used to pre-extract their icons at startup.
pub fn special_folder_paths() -> Vec<String> {
    path_detection::special_folder_paths()
}

/// Fallback detection using file attributes for cases where the OneDrive root
/// isn't covered by environment variables (e.g., secondary business accounts).
///
/// Calls GetFileAttributesW directly (fast cached filesystem call, no disk I/O).
/// NOT cached per drive letter — different paths on the same drive can have
/// different cloud attributes (e.g., C:\Users\Docs vs C:\Users\OneDrive).
pub fn path_has_cloud_attributes(path: &Path) -> bool {
    attributes::path_has_cloud_attributes(path)
}

/// Fast file/directory existence check using GetFileAttributesW.
///
/// CRITICAL: Unlike `path.exists()` which uses `CreateFileW` + `GetFileInformationByHandle`
/// (can trigger OneDrive file recall/download, blocking for 30-60s on cloud-only files),
/// `GetFileAttributesW` reads from the local cached attributes maintained by the
/// cloud filter driver — no network I/O, no file recall, returns in microseconds.
///
/// Use this instead of `path.exists()` anywhere on the UI thread or hot paths.
pub fn fast_path_exists(path: &Path) -> bool {
    attributes::fast_path_exists(path)
}

/// Fast directory check using GetFileAttributesW.
///
/// Returns true if the path exists AND is a directory.
/// Same performance characteristics as `fast_path_exists` — no OneDrive file recall.
pub fn fast_is_dir(path: &Path) -> bool {
    attributes::fast_is_dir(path)
}

/// Check if a file is currently open in any application.
/// Uses a simple heuristic: tries to open the file with exclusive access.
/// If it fails, the file is likely open in another application.
pub fn is_file_open(path: &Path) -> bool {
    attributes::is_file_open(path)
}

/// Determine sync status from file attributes.
/// Only assigns sync status when `is_cloud_sync` is true (path confirmed to be under a
/// cloud root: CfAPI sync roots such as OneDrive/Proton, or Google Drive roots).
/// Note: `is_cloud_sync` should already account for alternate mount points via
/// `path_has_cloud_attributes()` at the directory level. We intentionally do NOT
/// fall back to per-file cloud attributes here, because files copied FROM OneDrive
/// retain their cloud attributes even in non-OneDrive locations.
pub fn get_sync_status(attrs: u32, is_cloud_sync: bool) -> SyncStatus {
    attributes::get_sync_status(attrs, is_cloud_sync)
}

/// Re-read Cloud Files attributes for one path and convert them to a sync badge status.
///
/// Intended for watcher/open completion paths, not hot enumeration loops.
pub fn sync_status_for_path(path: &Path) -> Option<SyncStatus> {
    // Google Drive's overlays are refreshed asynchronously by the UI bridge;
    // CfAPI attributes cannot supply its per-file state.
    if is_google_drive_sync_path(path) {
        return None;
    }
    if !is_cloud_sync_path(path) {
        return None;
    }

    attributes::sync_status_for_cloud_path(path)
}

pub fn google_drive_cached_sync_status(path: &Path, ctx: &eframe::egui::Context) -> SyncStatus {
    google_drive_status::cached_status(path, ctx)
}

/// The badge a Cloud Files provider (OneDrive, Proton Drive, ...) reports for
/// `path`, which also shows pending uploads; `None` until it has been read.
/// Read on a worker thread: no Shell or filesystem call on the caller's thread.
pub fn cloud_provider_cached_sync_status(
    path: &Path,
    ctx: &eframe::egui::Context,
) -> Option<SyncStatus> {
    provider_state::cached_status(path, ctx)
}

/// Check if a file is available locally (not cloud-only).
/// Returns true if the file data is on disk, false if it needs download.
pub fn is_locally_available(path: &Path) -> bool {
    attributes::is_locally_available(path)
}

pub use pin_state::PinCommand;

/// Apply Cloud Files pin-state operation using Windows `attrib` flags.
///
/// - [`PinCommand::AlwaysKeepOnDevice`](src/infrastructure/onedrive/pin_state.rs:7) => `+P -U`
/// - [`PinCommand::FreeUpSpace`](src/infrastructure/onedrive/pin_state.rs:8) => `+U -P`
pub fn set_pin_state(path: &Path, command: PinCommand) -> std::io::Result<()> {
    pin_state::set_pin_state(path, command)
}

/// Result of a timeout-protected I/O operation
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IoTimeoutResult<T> {
    /// Operation completed successfully within timeout
    Ok(T),
    /// Operation timed out - file is likely cloud-only or network is slow
    Timeout,
    /// Operation failed with an error
    Err(std::io::ErrorKind),
}

impl<T> IoTimeoutResult<T> {
    /// Convert to Option, treating Timeout as None
    pub fn ok(self) -> Option<T> {
        match self {
            IoTimeoutResult::Ok(v) => Some(v),
            _ => None,
        }
    }

    /// Returns true if the operation timed out
    pub fn is_timeout(&self) -> bool {
        matches!(self, IoTimeoutResult::Timeout)
    }

    /// Returns true if the operation succeeded
    pub fn is_ok(&self) -> bool {
        matches!(self, IoTimeoutResult::Ok(_))
    }
}

/// Get file metadata with timeout protection.
/// CRITICAL for Cloud Files providers: prevents indefinite blocking on cloud-only files.
///
/// Returns:
/// - `Ok(metadata)` if successful within timeout
/// - `Timeout` if operation takes longer than timeout_ms
/// - `Err(kind)` if operation fails
pub fn metadata_with_timeout(path: &Path, timeout_ms: u64) -> IoTimeoutResult<std::fs::Metadata> {
    timeout_ops::metadata_with_timeout(path, timeout_ms)
}

/// Check if path exists with timeout protection.
/// CRITICAL for Cloud Files providers: `path.exists()` can trigger download of cloud-only files.
///
/// Returns:
/// - `Ok(true/false)` if successful within timeout
/// - `Timeout` if operation takes longer than timeout_ms
pub fn exists_with_timeout(path: &Path, timeout_ms: u64) -> IoTimeoutResult<bool> {
    timeout_ops::exists_with_timeout(path, timeout_ms)
}

/// Convenience function: Get metadata with default OneDrive timeout (100ms)
pub fn onedrive_metadata(path: &Path) -> IoTimeoutResult<std::fs::Metadata> {
    timeout_ops::onedrive_metadata(path)
}

/// Convenience function: Check exists with default OneDrive timeout (50ms)
pub fn onedrive_exists(path: &Path) -> IoTimeoutResult<bool> {
    timeout_ops::onedrive_exists(path)
}

/// Safely check if a file is locally available (not cloud-only).
///
/// Uses `GetFileAttributesW` which reads cached attributes from the cloud filter
/// driver — no file handle, no network I/O, returns in microseconds.
///
/// The cloud filter driver (e.g., OneDrive) is the authoritative source for
/// placeholder status. The Files app (and Windows Explorer) trust these attributes
/// without secondary `metadata()` verification. We follow the same pattern.
///
/// Previously this function did a secondary `std::fs::metadata()` call with timeout
/// to "double-check" availability, but this was unnecessary and expensive
/// (spawned a timeout thread per file). The `GetFileAttributesW` result is sufficient.
pub fn is_locally_available_safe(path: &Path) -> bool {
    is_locally_available(path)
}

pub fn directory_cache_is_recent(cached_at_ms: u64) -> bool {
    directory_cache_is_recent_from_duration_since_epoch(
        cached_at_ms,
        SystemTime::now().duration_since(UNIX_EPOCH),
    )
}

fn directory_cache_is_recent_from_duration_since_epoch(
    cached_at_ms: u64,
    now_since_epoch: Result<Duration, std::time::SystemTimeError>,
) -> bool {
    let Ok(now_since_epoch) = now_since_epoch else {
        return false;
    };
    let now_ms = now_since_epoch.as_millis() as u64;
    directory_cache_is_recent_at(cached_at_ms, now_ms)
}

fn directory_cache_is_recent_at(cached_at_ms: u64, now_ms: u64) -> bool {
    now_ms
        .checked_sub(cached_at_ms)
        .is_some_and(|age_ms| age_ms <= DIRECTORY_CACHE_MAX_AGE_MS)
}

/// Result type for directory enumeration with timeout
pub type DirectoryEntries = Vec<(String, u32, u64, u64, Option<u64>)>; // (name, attributes, size, modified, created)

/// Reads a directory with timeout protection for OneDrive.
/// This is CRITICAL because FindFirstFileW can block for 30-60 seconds on OneDrive folders.
///
/// Returns:
/// - `Ok(entries)` if successful within timeout
/// - `Timeout` if enumeration takes longer than timeout_ms
pub fn read_directory_with_timeout(
    path: &Path,
    timeout_ms: u64,
) -> IoTimeoutResult<DirectoryEntries> {
    directory_enum::read_directory_with_timeout(path, timeout_ms)
}

/// Convenience function: Read directory with default OneDrive timeout (5s)
pub fn onedrive_read_directory(path: &Path) -> IoTimeoutResult<DirectoryEntries> {
    directory_enum::onedrive_read_directory(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sync_status_none_when_not_cloud_sync() {
        assert_eq!(get_sync_status(0, false), SyncStatus::None);
    }

    #[test]
    fn test_sync_status_cloud_only() {
        assert_eq!(
            get_sync_status(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, true),
            SyncStatus::CloudOnly
        );
        assert_eq!(
            get_sync_status(FILE_ATTRIBUTE_OFFLINE, true),
            SyncStatus::CloudOnly
        );
    }

    #[test]
    fn test_sync_status_pinned() {
        assert_eq!(
            get_sync_status(FILE_ATTRIBUTE_PINNED, true),
            SyncStatus::Pinned
        );
    }

    #[test]
    fn test_sync_status_syncing() {
        assert_eq!(
            get_sync_status(FILE_ATTRIBUTE_RECALL_ON_OPEN, true),
            SyncStatus::Syncing
        );
    }

    #[test]
    fn test_sync_status_locally_available() {
        assert_eq!(get_sync_status(0, true), SyncStatus::LocallyAvailable);
    }

    #[test]
    fn test_sync_status_unpinned_shows_cloud_only() {
        // UNPINNED = "Free up space" intent, dehydration pending.
        // Should show CloudOnly immediately (before RECALL flags appear).
        assert_eq!(
            get_sync_status(FILE_ATTRIBUTE_UNPINNED, true),
            SyncStatus::CloudOnly
        );
    }

    #[test]
    fn test_cloud_flags_without_known_root_returns_none() {
        // Files with cloud attributes outside OneDrive paths should NOT get sync status.
        // This prevents false positives for files copied from OneDrive to other locations.
        assert_eq!(
            get_sync_status(FILE_ATTRIBUTE_PINNED, false),
            SyncStatus::None
        );
        assert_eq!(
            get_sync_status(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, false),
            SyncStatus::None
        );
    }

    #[test]
    fn directory_cache_is_recent_within_max_age() {
        let now_ms = 10_000;
        let cached_at_ms = now_ms - DIRECTORY_CACHE_MAX_AGE_MS;

        assert!(directory_cache_is_recent_at(cached_at_ms, now_ms));
    }

    #[test]
    fn directory_cache_is_stale_after_max_age() {
        let now_ms = 10_000;
        let cached_at_ms = now_ms - DIRECTORY_CACHE_MAX_AGE_MS - 1;

        assert!(!directory_cache_is_recent_at(cached_at_ms, now_ms));
    }

    #[test]
    fn directory_cache_future_timestamp_is_stale() {
        assert!(!directory_cache_is_recent_at(10_000, 9_000));
    }

    #[test]
    fn directory_cache_time_read_failure_is_stale() {
        let err = UNIX_EPOCH.duration_since(SystemTime::now()).unwrap_err();

        assert!(!directory_cache_is_recent_from_duration_since_epoch(
            1_000,
            Err(err)
        ));
    }
}
