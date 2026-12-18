//! Fast parallel folder size calculation using Win32 APIs
//!
//! Optimizations:
//! - FindFirstFileExW with FindExInfoBasic + FIND_FIRST_EX_LARGE_FETCH (batch I/O)
//! - Wide-string (Vec<u16>) path building — zero UTF-16↔UTF-8 round-trips
//! - Local accumulation with ordered progress updates
//! - Dedicated rayon thread pool with extra threads for I/O concurrency
//! - Start scanning subfolders while the root is still being enumerated

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;
use rayon::Scope;
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

mod enumeration;
mod pool;
use enumeration::scan_dir_wide_local;
use pool::ScanPool;

/// Reparse tags for junctions/symlinks — only these redirect to other locations.
const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA0000003;
const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000000C;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FolderScanResult {
    pub total_size: u64,
    pub file_count: u64,
    pub folder_count: u64,
    pub inaccessible_dir_count: u64,
    pub last_error_code: i32,
}

impl FolderScanResult {
    fn merge(&mut self, other: Self) {
        self.total_size = self.total_size.saturating_add(other.total_size);
        self.file_count = self.file_count.saturating_add(other.file_count);
        self.folder_count = self.folder_count.saturating_add(other.folder_count);
        self.inaccessible_dir_count = self
            .inaccessible_dir_count
            .saturating_add(other.inaccessible_dir_count);
        if other.last_error_code != 0 {
            self.last_error_code = other.last_error_code;
        }
    }
}

struct Scan<'a> {
    pool: &'a ScanPool,
    cancel: &'a AtomicBool,
    progress: &'a (dyn Fn(u64) + Sync),
    progress_state: Mutex<Progress>,
    work: Mutex<Work>,
}

#[derive(Default)]
struct Progress {
    totals: FolderScanResult,
    notifying: bool,
    deferred: Option<u64>,
}

#[derive(Default)]
struct Work {
    active: usize,
    pending: Vec<Vec<u16>>,
}

impl Scan<'_> {
    fn enumerate(&self, dir: &[u16], child: impl FnMut(Vec<u16>)) {
        let tail = scan_dir_wide_local(dir, self.cancel, child, |batch| self.publish(batch));
        self.publish(tail);
    }

    fn publish(&self, batch: FolderScanResult) {
        let mut state = self.progress_state.lock();
        if self.cancel.load(Ordering::Relaxed) {
            return;
        }
        state.totals.merge(batch);
        let mut size = state.totals.total_size;
        if state.notifying {
            // Retain the first positive update even if several small children
            // finish while the initial zero-size update is being delivered.
            if state.deferred.unwrap_or_default() == 0 {
                state.deferred = Some(size);
            }
            return;
        }

        // Only one thread delivers progress, in order. Other workers may keep
        // enumerating and merging while the callback runs, even if it blocks.
        state.notifying = true;
        loop {
            drop(state);
            (self.progress)(size);
            state = self.progress_state.lock();
            if self.cancel.load(Ordering::Relaxed) {
                break;
            }
            if let Some(deferred) = state.deferred.take() {
                size = deferred;
            } else if size != state.totals.total_size {
                size = state.totals.total_size;
            } else {
                break;
            }
        }
        state.notifying = false;
    }

    fn submit<'s>(&'s self, scope: &Scope<'s>, child: Vec<u16>) {
        let mut work = self.work.lock();
        work.pending.push(child);
        self.dispatch(scope, &mut work);
    }

    fn dispatch<'s>(&'s self, scope: &Scope<'s>, work: &mut Work) {
        if work.pending.is_empty() || self.cancel.load(Ordering::Relaxed) {
            return;
        }
        let Some(slot) = self.pool.try_reserve() else {
            return;
        };
        let child = work.pending.pop().unwrap();
        work.active += 1;
        scope.spawn(move |scope| {
            let _slot = slot;
            self.walk(scope, child);
        });
    }

    fn finish_root<'s>(&'s self, scope: &Scope<'s>) {
        // If other scans occupy the pool, the caller can drain its own
        // pending paths instead of waiting behind an unrelated tree.
        let mut work = self.work.lock();
        if work.active == 0 {
            if let Some(child) = work.pending.pop() {
                work.active += 1;
                drop(work);
                self.walk(scope, child);
            }
        }
    }

    fn next_pending<'s>(&'s self, scope: &Scope<'s>) -> Option<Vec<u16>> {
        let mut work = self.work.lock();
        // Retire under the same lock as submit, so a concurrent discovery
        // cannot leave a path queued with no worker to pick it up.
        let next = work.pending.pop();
        if next.is_none() {
            work.active -= 1;
        } else {
            // A competing scan may have freed a worker since submission.
            // Even a backlog of leaves can then regain parallelism.
            self.dispatch(scope, &mut work);
        }
        next
    }

    fn walk<'s>(&'s self, scope: &Scope<'s>, mut dir: Vec<u16>) {
        while !self.cancel.load(Ordering::Relaxed) {
            // Keep one child for this worker. Siblings can start immediately,
            // and a single-child chain uses one task and constant stack space.
            let mut next = None;
            self.enumerate(&dir, |child| {
                if let Some(sibling) = next.replace(child) {
                    self.submit(scope, sibling);
                }
            });
            let Some(child) = next.or_else(|| self.next_pending(scope)) else {
                break;
            };
            dir = child;
        }
    }
}

/// Calculate a folder's total size using parallel Win32 directory enumeration.
///
/// Returns `None` if cancelled, `Some(FolderScanResult)` otherwise.
pub fn calculate_folder_size_parallel(
    root: &Path,
    cancel: &Arc<AtomicBool>,
    progress_callback: impl Fn(u64) + Send + Sync,
) -> Option<FolderScanResult> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    scan_with_pool(ScanPool::shared(), root, cancel, &progress_callback)
}

fn scan_with_pool(
    pool: &ScanPool,
    root: &Path,
    cancel: &AtomicBool,
    progress: &(dyn Fn(u64) + Sync),
) -> Option<FolderScanResult> {
    let scan = Scan {
        pool,
        cancel,
        progress,
        progress_state: Mutex::default(),
        work: Mutex::default(),
    };
    // Keep root I/O on the caller. The scope joins every submitted child
    // before returning, including on cancellation.
    pool.threads.in_place_scope(|scope| {
        scan.enumerate(&path_to_wide(root), |child| scan.submit(scope, child));
        scan.finish_root(scope);
    });

    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    let snapshot = scan.progress_state.into_inner().totals;
    if snapshot.inaccessible_dir_count > 0 {
        log::warn!(
            "[FOLDER-SIZE] Enumeration skipped inaccessible directories count={} last_error_code={}",
            snapshot.inaccessible_dir_count,
            snapshot.last_error_code
        );
    }

    Some(snapshot)
}

// ── Helper functions ────────────────────────────────────────────────────────

/// Convert a `Path` to a null-terminated wide string (no trailing backslash).
fn path_to_wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    // Remove trailing backslash if present (but keep root like C:\)
    if wide.len() > 3 && wide.last() == Some(&(b'\\' as u16)) {
        wide.pop();
    }
    wide
}

/// Build a search pattern `dir\*\0` from a wide-string directory path.
#[inline]
fn build_search_pattern(dir_wide: &[u16]) -> Vec<u16> {
    let mut pattern = Vec::with_capacity(dir_wide.len() + 3);
    pattern.extend_from_slice(dir_wide);
    if pattern.last() != Some(&(b'\\' as u16)) {
        pattern.push(b'\\' as u16);
    }
    pattern.push(b'*' as u16);
    pattern.push(0); // null terminator
    pattern
}

/// Build a child path `parent\name` as wide string from parent wide + cFileName.
#[inline]
fn build_child_wide(parent_wide: &[u16], c_file_name: &[u16]) -> Vec<u16> {
    let name_len = c_file_name
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(c_file_name.len());

    let mut child = Vec::with_capacity(parent_wide.len() + 1 + name_len);
    child.extend_from_slice(parent_wide);
    if child.last() != Some(&(b'\\' as u16)) {
        child.push(b'\\' as u16);
    }
    child.extend_from_slice(&c_file_name[..name_len]);
    child
}

/// Check if cFileName is "." or ".."
#[inline(always)]
fn is_dot_or_dotdot(name: &[u16]) -> bool {
    let first = name[0];
    if first != b'.' as u16 {
        return false;
    }
    let second = name[1];
    second == 0 || (second == b'.' as u16 && name[2] == 0)
}

/// Check if a reparse point is a junction or symlink (should be skipped).
#[inline(always)]
pub(crate) fn is_junction_or_symlink(attrs: u32, reparse_tag: u32) -> bool {
    if (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) == 0 {
        return false;
    }
    reparse_tag == IO_REPARSE_TAG_MOUNT_POINT || reparse_tag == IO_REPARSE_TAG_SYMLINK
}

#[cfg(test)]
mod tests;
