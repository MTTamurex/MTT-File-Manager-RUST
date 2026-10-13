//! Read-only cleanup scanner
//!
//! Walks the built-in category roots and produces first-level deletion
//! candidates. The scanner never writes, never follows reparse points, and
//! applies the age filter conservatively: a directory only qualifies when
//! nothing inside it was modified after the cutoff, so deleting the folder
//! can never take a recently-touched file with it.

use crate::domain::cleanup::{CleanupCandidate, CleanupCategory, SharedCleanupScanProgress};
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

/// Never follow (or delete) reparse points. Junctions are not reported as
/// symlinks by `std`, so the raw attribute bit is the only reliable signal.
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

/// Cap on candidates per category. First-level entries of temp/cache roots
/// are expected in the hundreds; this only guards pathological systems. It
/// is per category so one huge root cannot starve the others, and hitting it
/// is reported to the UI (`truncated`).
const MAX_CANDIDATES_PER_CATEGORY: usize = 5_000;

/// Depth limit for measuring folder sizes.
const MAX_MEASURE_DEPTH: usize = 16;

/// Final message from the scan worker to the UI thread. The generation id
/// lets the UI reject results from a superseded scan job.
#[derive(Debug)]
pub enum CleanupScanMessage {
    Completed {
        generation: u64,
        candidates: Vec<CleanupCandidate>,
        /// True when at least one category hit the per-category cap.
        truncated: bool,
    },
    Failed {
        generation: u64,
        error: String,
    },
}

/// Everything the scan job needs. `cutoff_unix` = "modified before this
/// moment" (unix seconds): only entries strictly older than the cutoff
/// qualify.
pub struct CleanupScanJob {
    pub categories: Vec<CleanupCategory>,
    pub cutoff_unix: u64,
    pub cancel: Arc<AtomicBool>,
    pub progress: SharedCleanupScanProgress,
    pub sender: Sender<CleanupScanMessage>,
    pub generation: u64,
}

/// Runs the whole scan synchronously; call from a worker thread via
/// `spawn_named`. Always sends exactly one message (Completed or Failed).
pub fn run_cleanup_scan(job: CleanupScanJob) {
    let generation = job.generation;
    let result = scan_all(&job);
    let message = match result {
        Ok(ScanResult {
            candidates,
            truncated,
        }) => CleanupScanMessage::Completed {
            generation,
            candidates,
            truncated,
        },
        Err(error) => CleanupScanMessage::Failed { generation, error },
    };
    let _ = job.sender.send(message);
}

struct ScanResult {
    candidates: Vec<CleanupCandidate>,
    truncated: bool,
}

fn scan_all(job: &CleanupScanJob) -> Result<ScanResult, String> {
    let mut candidates = Vec::new();
    let mut truncated = false;
    'outer: for category in &job.categories {
        let category_start = candidates.len();
        for root in &category.roots {
            if job.cancel.load(Ordering::Relaxed) {
                break 'outer;
            }
            scan_root(job, category, root, category_start, &mut candidates);
            if candidates.len() - category_start >= MAX_CANDIDATES_PER_CATEGORY {
                truncated = true;
                break;
            }
        }
    }
    Ok(ScanResult {
        candidates,
        truncated,
    })
}

fn scan_root(
    job: &CleanupScanJob,
    category: &CleanupCategory,
    root: &Path,
    category_start: usize,
    candidates: &mut Vec<CleanupCandidate>,
) {
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        // Unreadable root (missing, no permission): no candidates, not fatal.
        Err(error) => {
            log::debug!("[Cleanup] Root '{}' unreadable: {}", root.display(), error);
            return;
        }
    };

    for entry in entries.flatten() {
        if candidates.len() - category_start >= MAX_CANDIDATES_PER_CATEGORY
            || job.cancel.load(Ordering::Relaxed)
        {
            return;
        }
        let path = entry.path();
        // Containment guard: the entry must remain inside the declared root.
        if !category.contains_path(&path) {
            continue;
        }
        let metadata = match entry.metadata() {
            Ok(metadata) => metadata,
            Err(_) => continue,
        };
        if metadata.file_type().is_symlink()
            || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            continue;
        }
        let activity_unix = last_activity_unix(&metadata);
        // Pattern-restricted roots only accept matching first-level files.
        let passes_pattern = match &category.file_patterns {
            Some(patterns) => {
                !metadata.is_dir() && file_matches_patterns(&path, patterns.as_slice())
            }
            None => true,
        };
        if !passes_pattern {
            continue;
        }

        let candidate = if metadata.is_dir() {
            let Some((size, newest_descendant)) = measure_directory(
                &path,
                &|| job.cancel.load(Ordering::Relaxed),
                job.cutoff_unix,
            ) else {
                continue;
            };
            // Conservative: the folder's own times must also be older than
            // the cutoff — a recently active folder may still be in use.
            let effective_modified = activity_unix.max(newest_descendant);
            if effective_modified >= job.cutoff_unix || !can_open_for_delete(&path, true) {
                continue;
            }
            CleanupCandidate {
                path,
                category_id: category.id,
                size,
                is_dir: true,
                modified_unix: effective_modified,
            }
        } else {
            if activity_unix >= job.cutoff_unix || !can_open_for_delete(&path, false) {
                continue;
            }
            CleanupCandidate {
                path,
                category_id: category.id,
                size: metadata.len(),
                is_dir: false,
                modified_unix: activity_unix,
            }
        };

        publish_progress(job, &candidate);
        candidates.push(candidate);
    }
}

/// Recursively measures a folder: total size plus the newest activity time
/// (modified or created) found anywhere inside. Returns `None` when the folder must not be a candidate:
/// anything inside was modified after the cutoff, or any entry could not be
/// read (its age is unknown) — conservative: skip rather than risk recent
/// data. Also used by the delete worker to revalidate folders.
pub(crate) fn measure_directory(
    dir: &Path,
    cancelled: &dyn Fn() -> bool,
    cutoff_unix: u64,
) -> Option<(u64, u64)> {
    measure_directory_at_depth(dir, cancelled, cutoff_unix, 0)
}

fn measure_directory_at_depth(
    dir: &Path,
    cancelled: &dyn Fn() -> bool,
    cutoff_unix: u64,
    depth: usize,
) -> Option<(u64, u64)> {
    if depth > MAX_MEASURE_DEPTH || cancelled() {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    let mut total = 0_u64;
    let mut newest = 0_u64;
    for entry in entries {
        if cancelled() {
            return None;
        }
        let entry = entry.ok()?;
        let metadata = entry.metadata().ok()?;
        if metadata.file_type().is_symlink()
            || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            continue;
        }
        newest = newest.max(last_activity_unix(&metadata));
        if metadata.is_dir() {
            let (child_size, child_newest) =
                measure_directory_at_depth(&entry.path(), cancelled, cutoff_unix, depth + 1)?;
            total = total.saturating_add(child_size);
            newest = newest.max(child_newest);
        } else {
            total = total.saturating_add(metadata.len());
        }
        if newest >= cutoff_unix {
            // Something inside is too recent: the folder never qualifies and
            // continuing to measure only wastes I/O.
            return None;
        }
    }
    Some((total, newest))
}

/// Latest of the modified and created times (unix seconds). Extraction and
/// copies keep an old modified time, so a file that just appeared would look
/// old without its creation time.
pub(crate) fn last_activity_unix(metadata: &std::fs::Metadata) -> u64 {
    system_time_to_unix(metadata.modified().ok()).max(system_time_to_unix(metadata.created().ok()))
}

/// False when the entry cannot be deleted right now: the user lacks delete
/// permission (e.g. admin-only error reports) or another process holds it
/// open without delete sharing (e.g. Explorer's thumbnail cache). The probe
/// asks only for DELETE access and shares everything, so it never disturbs
/// other handles.
fn can_open_for_delete(path: &Path, is_dir: bool) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE: u32 = 0x0001_0000;
    const FILE_SHARE_ALL: u32 = 0x1 | 0x2 | 0x4;
    // Required to open a directory handle.
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    let mut options = std::fs::OpenOptions::new();
    options.access_mode(DELETE).share_mode(FILE_SHARE_ALL);
    if is_dir {
        options.custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    }
    options.open(path).is_ok()
}

fn file_matches_patterns(path: &Path, patterns: &[&str]) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let lowered = name.to_ascii_lowercase();
    patterns.iter().any(|pattern| lowered.starts_with(pattern))
}

fn system_time_to_unix(time: Option<std::time::SystemTime>) -> u64 {
    time.and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Adds one accepted candidate to the shared progress counters.
fn publish_progress(job: &CleanupScanJob, candidate: &CleanupCandidate) {
    if let Ok(mut progress) = job.progress.lock() {
        progress.entries_seen += 1;
        progress.bytes_found = progress.bytes_found.saturating_add(candidate.size);
    }
}

#[cfg(test)]
mod tests;
