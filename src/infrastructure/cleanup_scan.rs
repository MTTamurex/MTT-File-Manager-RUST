//! Read-only cleanup scanner
//!
//! Walks the built-in category roots and produces first-level deletion
//! candidates. The scanner never writes, never follows reparse points, and
//! applies the optional age filter to each entry and all its descendants.

mod estimate;
mod measurement;
mod walk;

use crate::domain::cleanup::{
    CleanupCandidate, CleanupCategory, CleanupCategoryId, SharedCleanupScanProgress,
};
use crate::domain::undo::FileIdentity;
use crate::infrastructure::cleanup_rules::valid_cleanup_root;
use crate::infrastructure::delete_engine::permanent::{pin_ancestors, FolderPins};
use crate::infrastructure::security::normalize_for_shell_apis;
use crate::infrastructure::windows::shell_operations::{
    comparable_path, item_identity_from_handle,
};
pub(crate) use measurement::{
    is_reparse_point, measure_entry, prepare_removal, CheckedEntry, LinkChanges, MeasureError,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use walk::{Level, Scan};

/// Cap on candidates per category. First-level entries of temp/cache roots
/// are expected in the hundreds; this only guards pathological systems. It
/// is per category so one huge root cannot starve the others. Report a
/// truncated list only when another eligible item actually had to be omitted.
const MAX_CANDIDATES_PER_CATEGORY: usize = 5_000;

/// Final message from the scan worker to the UI thread. The generation id
/// lets the UI reject results from a superseded scan job.
#[derive(Debug)]
pub enum CleanupScanMessage {
    Completed {
        generation: u64,
        candidates: Vec<CleanupCandidate>,
        /// True when at least one category exceeded the per-category cap.
        truncated: bool,
    },
    Failed {
        generation: u64,
        error: String,
    },
}

/// `cutoff_unix` is an exclusive upper bound on creation and modification
/// time. `None` includes items of any age, even in the current second.
pub struct CleanupScanJob {
    pub categories: Vec<CleanupCategory>,
    pub cutoff_unix: Option<u64>,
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
    if let Ok(mut progress) = job.progress.lock() {
        progress.category_index = None;
        progress.category_indexed = None;
    }
}

struct ScanResult {
    candidates: Vec<CleanupCandidate>,
    truncated: bool,
}

fn scan_all(job: &CleanupScanJob) -> Result<ScanResult, String> {
    let mut candidates = Vec::new();
    let mut truncated = false;
    let mut pins = FolderPins::new();
    let (categories, index_roots) = verified_categories(job, &mut pins);
    let estimates = estimate::Estimates::start(job, index_roots);
    let pool = walk::scan_pool(&categories);
    let scan = Scan {
        job,
        pool: pool.as_ref(),
    };
    'outer: for (index, category) in categories.iter().enumerate() {
        if job.cancel.load(Ordering::Relaxed) {
            break;
        }
        if let Ok(mut progress) = job.progress.lock() {
            progress.category_index = Some(index);
            progress.category_start = progress.examined;
            progress.category_indexed = None;
        }
        if let Some(estimates) = &estimates {
            estimates.request(index);
        }
        let category_end = candidates.len() + MAX_CANDIDATES_PER_CATEGORY;
        for root in &category.roots {
            if job.cancel.load(Ordering::Relaxed) {
                break 'outer;
            }
            if scan_root(scan, category, root, &pins, category_end, &mut candidates) {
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

/// A redirected TEMP can overlap another category, including via a short
/// Windows name. Reserve opt-in roots first and the generic user TEMP last,
/// without changing the order in which the categories are scanned. Keep the
/// original paths for review and the resolved drive paths for the index.
fn verified_categories(
    job: &CleanupScanJob,
    pins: &mut FolderPins,
) -> (Vec<CleanupCategory>, Vec<Vec<PathBuf>>) {
    let mut categories = job.categories.clone();
    let mut index_roots = vec![Vec::new(); categories.len()];
    let mut priority: Vec<_> = categories.iter_mut().enumerate().collect();
    priority.sort_by_key(|(_, category)| {
        (
            category.id.selected_by_default(),
            category.id == CleanupCategoryId::UserTemp,
        )
    });
    let mut reserved = Vec::<PathBuf>::new();
    for (index, category) in priority {
        category.roots.retain(|root| {
            if job.cancel.load(Ordering::Relaxed) || !valid_cleanup_root(root) {
                return false;
            }
            let Ok(canonical) = pin_ancestors(root, pins).and_then(|_| root.canonicalize()) else {
                // Even an absent or inaccessible cache reserves its location.
                // Resolve only an already pinned ancestor, never a refused link.
                let protected = root
                    .ancestors()
                    .skip(1)
                    .find(|p| matches!(pins.get(*p), Some(Ok(_))))
                    .and_then(|p| Some(p.canonicalize().ok()?.join(root.strip_prefix(p).ok()?)));
                reserved.push(PathBuf::from(comparable_path(
                    protected.as_deref().unwrap_or(root),
                )));
                return false;
            };
            let key = PathBuf::from(comparable_path(&canonical));
            if reserved
                .iter()
                .any(|other| key.starts_with(other) || other.starts_with(&key))
            {
                return false;
            }
            reserved.push(key);
            if !valid_cleanup_root(&canonical) {
                return false;
            }
            index_roots[index].push(normalize_for_shell_apis(&canonical));
            true
        });
    }
    (categories, index_roots)
}

/// Read from the same handle that prevents the root from being renamed.
/// Its timestamps can change legitimately as files are added or removed.
pub(crate) fn pinned_root_identity(root: &Path, pins: &FolderPins) -> Option<FileIdentity> {
    let folder = pins.get(root)?.as_ref().ok()?;
    item_identity_from_handle(folder).ok()
}

/// Returns true if an eligible item could not fit in this category's list.
fn scan_root(
    scan: Scan<'_>,
    category: &CleanupCategory,
    root: &Path,
    pins: &FolderPins,
    category_end: usize,
    candidates: &mut Vec<CleanupCandidate>,
) -> bool {
    let Some(root_identity) = pinned_root_identity(root, pins) else {
        return false;
    };
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        // Unreadable root (missing, no permission): no candidates, not fatal.
        Err(error) => {
            log::debug!("[Cleanup] Unreadable category root: {:?}", error.kind());
            return false;
        }
    };

    let level = Level::Root {
        category,
        remaining: category_end - candidates.len(),
    };
    scan.visit(entries, level, |path, is_dir, measured| {
        if let Ok(mut progress) = scan.job.progress.lock() {
            progress.entries_seen += 1;
            progress.bytes_found = progress.bytes_found.saturating_add(measured.size);
        }
        candidates.push(CleanupCandidate {
            path,
            category_id: category.id,
            size: measured.size,
            is_dir,
            modified_unix: measured.modified_unix,
            root_identity,
            metadata_stamp: measured.metadata_stamp,
        });
    })
    .unwrap_or(false)
}

#[cfg(test)]
mod tests;
