use std::sync::Arc;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::{
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
    FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_CREATION, FILE_NOTIFY_CHANGE_DIR_NAME,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
};
use windows::Win32::System::Threading::WaitForSingleObject;

use super::wait_for_shutdown_or_timeout;
use crate::file_index;
use crate::fs_walker;
use crate::index_db;
use crate::indexing_progress::IndexingProgress;
use crate::volume_indices::{SharedVolumeIndices, VolumeIndexHandle};
use crate::volume_lifecycle::VolumeStopSignal;

mod cache;
mod scan_schedule;

use scan_schedule::ScanSchedule;

const NON_USN_WAIT_STEP: std::time::Duration = std::time::Duration::from_millis(500);

#[derive(Clone, Copy)]
struct NonUsnScanCadence {
    periodic_interval: std::time::Duration,
    min_trigger_gap: std::time::Duration,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NonUsnWaitResult {
    Shutdown,
    Triggered,
    Timeout,
}

pub(crate) fn index_filesystem_fallback(
    volume: super::IndexVolume,
    indices: SharedVolumeIndices,
    indexing_progress: Arc<IndexingProgress>,
    db: Arc<index_db::IndexDb>,
    shutdown: VolumeStopSignal,
) {
    let super::IndexVolume {
        drive_letter,
        ref volume_id,
        volume_serial,
        ref file_system,
    } = volume;
    if shutdown.is_stopped() {
        indexing_progress.clear(drive_letter);
        return;
    }
    let persisted_record_estimate = cache::matching_record_estimate(&db, &volume);

    let cadence = non_usn_scan_cadence(file_system);
    let fs_lower = file_system.to_ascii_lowercase();
    // Treat change notifications as an early-rescan hint on every non-USN
    // filesystem, including FAT/exFAT. Some FAT drivers miss cross-process
    // notifications, so the bounded periodic scan remains the correctness
    // fallback for those filesystems.
    let change_monitor = NonUsnChangeMonitor::new(drive_letter);

    eprintln!(
        "[SCAN] Starting fallback indexer for {}:\\ (filesystem: {}, periodic={}s, trigger-gap={}s, change-monitor={})",
        drive_letter,
        file_system,
        cadence.periodic_interval.as_secs(),
        cadence.min_trigger_gap.as_secs(),
        if change_monitor.is_some() {
            "enabled"
        } else {
            "disabled"
        }
    );

    // Publish the persisted snapshot immediately; reconcile it on the normal
    // periodic/change-notification schedule instead of rescanning at startup.
    let mut handle: Option<VolumeIndexHandle> = None;
    if let Some(cached_index) = cache::load_cached_index(&db, &volume, persisted_record_estimate) {
        let cached_count = cached_index.records.len();

        let Some(published) = shutdown.publish_index(&indices, cached_index) else {
            return;
        };
        handle = Some(published);
        crate::startup_trace::event(
            Some(drive_letter),
            "fallback_ready_cached",
            &[("records", cached_count as u64)],
        );
        // The dispatcher marks a new worker as `starting`. Once the persisted
        // snapshot is published, clear that provisional state so clients see
        // the usable cached index as ready while the fallback scan is deferred.
        indexing_progress.clear(drive_letter);
        crate::memory_trim::request_trim(format!("{}:\\ fallback cache load", drive_letter));
        eprintln!(
            "[SCAN] {}:\\ Loaded {} cached records; deferring reconciliation scan",
            drive_letter, cached_count
        );
    }
    if handle.is_none() {
        crate::startup_trace::event(Some(drive_letter), "fallback_cache_unavailable", &[]);
    }

    // Adaptive backoff: if consecutive scans show no change in record count,
    // increase the wait interval (up to 3× the base) to reduce I/O on idle volumes.
    // Reset to base interval as soon as a change is detected.
    // Note: record count alone can miss renames (delete+create = same count).
    // Change notifications accelerate a refresh when available, while physical
    // FAT-family volumes retain the base interval to bound stale search results
    // if their driver does not deliver cross-process events.
    let max_interval = max_non_usn_scan_interval(&fs_lower, cadence.periodic_interval);
    let mut current_interval = cadence.periodic_interval;
    let mut prev_record_count: Option<usize> = persisted_record_estimate;
    let mut scan_schedule = ScanSchedule::new(handle.as_ref());

    loop {
        if shutdown.is_stopped() {
            break;
        }

        if !scan_schedule.wait_until_due(
            &mut current_interval,
            cadence,
            |interval| {
                if let Some(monitor) = &change_monitor {
                    monitor.wait_for_change_or_timeout(&shutdown, interval)
                } else if wait_for_shutdown_or_timeout(&shutdown, interval) {
                    NonUsnWaitResult::Shutdown
                } else {
                    NonUsnWaitResult::Timeout
                }
            },
            |delay| wait_for_shutdown_or_timeout(&shutdown, delay),
        ) {
            break;
        }

        let _trim_exclusion = crate::memory_trim::begin_trim_exclusion();
        let scan_started = std::time::Instant::now();
        crate::startup_trace::event(
            Some(drive_letter),
            "fallback_scan_started",
            &[("existing_cache", u64::from(handle.is_some()))],
        );
        let Some(_build_permit) = super::wait_for_index_build(&shutdown) else {
            break;
        };
        crate::memory_trim::log_process_memory(&format!(
            "{}:\\ before fallback filesystem scan",
            drive_letter
        ));

        let mut scanned_index = prev_record_count
            .map(|estimate| file_index::VolumeIndex::with_estimated_records(drive_letter, estimate))
            .unwrap_or_else(|| file_index::VolumeIndex::empty(drive_letter));
        scanned_index.volume_id = volume_id.clone();
        scanned_index.volume_serial = volume_serial;
        scanned_index.state = file_index::IndexState::Scanning;
        // A refresh keeps the published snapshot available. Do not report it
        // as the initial creation of an index to clients.
        let scan_phase = if handle.is_some() {
            "filesystem_refresh"
        } else {
            "filesystem_scan"
        };
        indexing_progress.set_scanning(drive_letter, 0, scan_phase);

        match fs_walker::scan_volume(drive_letter, &mut scanned_index, &shutdown, |count| {
            indexing_progress.update(
                drive_letter,
                "scanning",
                count,
                scan_phase,
                Some(count),
                None,
            )
        }) {
            Ok(stats) => {
                scanned_index.journal_id = 0;
                scanned_index.last_usn = 0;
                scanned_index.state = file_index::IndexState::Ready;

                let persist_total = scanned_index.records.len() as u64;
                indexing_progress.update(
                    drive_letter,
                    "scanning",
                    persist_total,
                    "persisting",
                    Some(0),
                    Some(persist_total),
                );
                if let Err(e) = db.save_volume(&scanned_index, |inserted, total| {
                    indexing_progress.update(
                        drive_letter,
                        "scanning",
                        persist_total,
                        "persisting",
                        Some(inserted),
                        Some(total),
                    )
                }) {
                    eprintln!(
                        "[SCAN] {}:\\ Failed to save fallback index: {}",
                        drive_letter,
                        crate::redact_paths(&e.to_string())
                    );
                }
                scanned_index.clear_pending();
                // SEC: Prune stale dir_modified_at entries.
                scanned_index.prune_old_modifications(std::time::Duration::from_secs(
                    mtt_search_protocol::PATH_MODIFICATION_RETENTION_SECS.into(),
                ));
                scanned_index.shrink_to_fit();

                let records = stats.records_indexed;
                let Some(published) = shutdown.publish_index(&indices, scanned_index) else {
                    break;
                };
                handle = Some(published);
                crate::startup_trace::event(
                    Some(drive_letter),
                    "fallback_ready_scanned",
                    &[
                        ("elapsed_ms", scan_started.elapsed().as_millis() as u64),
                        ("records", records as u64),
                    ],
                );
                indexing_progress.clear(drive_letter);
                crate::memory_trim::request_trim(format!("{}:\\ fallback scan", drive_letter));

                // Adaptive backoff based on whether record count changed.
                let changed = prev_record_count != Some(records);
                prev_record_count = Some(records);

                if changed {
                    current_interval = cadence.periodic_interval;
                } else {
                    // Double the interval, capped at max_interval.
                    current_interval = (current_interval * 2).min(max_interval);
                }

                eprintln!(
                    "[SCAN] {}:\\ Indexed {} records ({} directories, {} read errors) in {:.2}s (next in {}s)",
                    drive_letter,
                    records,
                    stats.directories_scanned,
                    stats.errors,
                    stats.elapsed.as_secs_f64(),
                    current_interval.as_secs()
                );
            }
            Err(e) => {
                if shutdown.is_stopped() {
                    break;
                }
                indexing_progress.set_error(
                    drive_letter,
                    scanned_index.records.len() as u64,
                    scan_phase,
                );
                eprintln!(
                    "[SCAN] {}:\\ Full scan failed: {}",
                    drive_letter,
                    crate::redact_paths(&e)
                );

                if let Some(h) = handle.as_ref() {
                    let mut existing = h.write();
                    if existing.records.is_empty() {
                        existing.state = file_index::IndexState::Error(e.clone());
                    }
                }
            }
        }

        drop(_trim_exclusion);
        crate::memory_trim::log_process_memory(&format!(
            "{}:\\ after fallback filesystem scan",
            drive_letter
        ));
        drop(_build_permit);
    }

    eprintln!("[SCAN] {}:\\ Fallback indexer stopped", drive_letter);
}

fn non_usn_scan_cadence(file_system: &str) -> NonUsnScanCadence {
    let fs = file_system.to_ascii_lowercase();
    if is_virtual_or_fuse_fs(&fs) {
        NonUsnScanCadence {
            periodic_interval: std::time::Duration::from_secs(30),
            min_trigger_gap: std::time::Duration::from_secs(3),
        }
    } else if is_fat_family_fs(&fs) {
        NonUsnScanCadence {
            periodic_interval: std::time::Duration::from_secs(120),
            min_trigger_gap: std::time::Duration::from_secs(15),
        }
    } else {
        NonUsnScanCadence {
            periodic_interval: std::time::Duration::from_secs(90),
            min_trigger_gap: std::time::Duration::from_secs(10),
        }
    }
}

fn is_virtual_or_fuse_fs(fs: &str) -> bool {
    fs.contains("cryptofs") || fs.contains("fuse") || fs.contains("dokan") || fs.contains("winfsp")
}

fn is_fat_family_fs(fs: &str) -> bool {
    matches!(fs, "exfat" | "fat32" | "fat" | "fat16" | "fat12")
}

fn max_non_usn_scan_interval(file_system: &str, base: std::time::Duration) -> std::time::Duration {
    if is_fat_family_fs(file_system) {
        base
    } else {
        base * 3
    }
}

struct NonUsnChangeMonitor {
    handle: HANDLE,
}

impl NonUsnChangeMonitor {
    fn new(drive_letter: char) -> Option<Self> {
        let root = format!("{}:\\", drive_letter);
        let wide_root: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();

        let notify_filter = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_ATTRIBUTES
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_LAST_WRITE
            | FILE_NOTIFY_CHANGE_CREATION;

        let handle = unsafe {
            FindFirstChangeNotificationW(PCWSTR(wide_root.as_ptr()), true, notify_filter)
        };

        match handle {
            Ok(h) if h != INVALID_HANDLE_VALUE => Some(Self { handle: h }),
            Ok(_) => {
                eprintln!(
                    "[SCAN] {}:\\ change monitor unavailable: invalid handle",
                    drive_letter
                );
                None
            }
            Err(e) => {
                eprintln!(
                    "[SCAN] {}:\\ change monitor unavailable: {}",
                    drive_letter,
                    crate::redact_paths(&e.to_string())
                );
                None
            }
        }
    }

    fn wait_for_change_or_timeout(
        &self,
        shutdown: &VolumeStopSignal,
        timeout: std::time::Duration,
    ) -> NonUsnWaitResult {
        let start = std::time::Instant::now();

        while start.elapsed() < timeout {
            if shutdown.is_stopped() {
                return NonUsnWaitResult::Shutdown;
            }

            let remaining = timeout.saturating_sub(start.elapsed());
            let wait_for = NON_USN_WAIT_STEP.min(remaining);
            let wait_ms = wait_for.as_millis().min(u32::MAX as u128) as u32;
            let wait = unsafe { WaitForSingleObject(self.handle, wait_ms) };

            if wait == WAIT_OBJECT_0 {
                let rearmed = unsafe { FindNextChangeNotification(self.handle).is_ok() };
                if !rearmed {
                    eprintln!(
                        "[SCAN] non-USN change monitor rearm failed; falling back to periodic scans"
                    );
                    return NonUsnWaitResult::Timeout;
                }
                return NonUsnWaitResult::Triggered;
            }

            if wait == WAIT_TIMEOUT {
                continue;
            }

            eprintln!(
                "[SCAN] non-USN change monitor wait failed with status {}",
                wait.0
            );
            return NonUsnWaitResult::Timeout;
        }

        if shutdown.is_stopped() {
            NonUsnWaitResult::Shutdown
        } else {
            NonUsnWaitResult::Timeout
        }
    }
}

impl Drop for NonUsnChangeMonitor {
    fn drop(&mut self) {
        unsafe {
            let _ = FindCloseChangeNotification(self.handle);
        }
    }
}

#[cfg(test)]
#[path = "non_usn_tests.rs"]
mod tests;
