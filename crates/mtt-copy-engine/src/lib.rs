//! Filesystem copy/move engine with operation-local conflicts and staged copies.
//! No Shell, clipboard, recycling or standalone deletion operations are exposed.
mod active_files;
mod cache;
pub mod conflicts;
mod control;
mod directories;
mod failures;
mod moving;
mod ordering;
mod path_resolution;
mod plan;
mod platform;
mod profile;
mod replacement;
mod scheduler;
mod staging;
mod target;
mod telemetry;
mod verify;
pub use control::PauseState;
pub use failures::ItemFailure;
pub use profile::PolicyInfo;
pub use telemetry::{
    InventorySnapshot, MoveStrategy, Phase, StageTimingSnapshot, Telemetry, TimingSnapshot,
};

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

#[derive(Default)]
pub struct Progress {
    pub files_moved: AtomicUsize,
    pub directories_moved: AtomicUsize,
    /// Directories actually created in the destination, excluding merges.
    pub directories_created: AtomicUsize,
    pub sources_retained: AtomicUsize,
    interactive_started: AtomicBool,
    preflight_failure: OnceLock<PathBuf>,
    pub conflicts: conflicts::Conflicts,
    pub items_skipped: AtomicUsize,
    cancel: AtomicBool,
    control: control::Control,
    active: active_files::ActiveFiles,
    pub total_files: AtomicUsize,
    pub total_bytes: AtomicU64,
    pub files_copied: AtomicUsize,
    pub bytes_copied: AtomicU64,
    pub copying: AtomicBool,
    /// Compare every copy byte for byte with its source before publishing it
    /// (and, when moving, before removing the source). Set before starting.
    pub verify: AtomicBool,
    /// Bytes already read back and found equal, while `verify` is on.
    pub bytes_verified: AtomicU64,
    pub telemetry: Telemetry,
}

impl Progress {
    /// Work done and work to do, in bytes. Verified copies read every byte
    /// back once more, so that reading counts as much as the copying.
    pub fn work(&self) -> (u64, u64) {
        let total = self.total_bytes.load(Ordering::Relaxed);
        let copied = self.bytes_copied.load(Ordering::Relaxed).min(total);
        if !self.verify.load(Ordering::Relaxed) {
            return (copied, total);
        }
        let verified = self.bytes_verified.load(Ordering::Relaxed).min(total);
        (copied + verified, total.saturating_mul(2))
    }

    /// Every byte is copied and only the reading back is left.
    pub fn verifying(&self) -> bool {
        let total = self.total_bytes.load(Ordering::Relaxed);
        self.verify.load(Ordering::Relaxed)
            && total > 0
            && self.bytes_copied.load(Ordering::Relaxed) >= total
            && self.bytes_verified.load(Ordering::Relaxed) < total
    }
}

#[derive(Default, Debug)]
pub struct Summary {
    pub files_moved: usize,
    pub directories_moved: usize,
    pub sources_retained: usize,
    /// Only sources actually removed by this operation, with their final targets.
    pub moved_pairs: Vec<(PathBuf, PathBuf)>,
    /// Directory roots moved as atomic namespace operations, without enumeration.
    pub fast_moved_directory: Option<(PathBuf, PathBuf)>,
    pub items_skipped: usize,
    /// Published files and newly placed roots, including partially populated
    /// ones. A pre-existing merge root can contain untouched descendants.
    pub destinations: Vec<PathBuf>,
    /// Top-level file targets approved for Replace during preflight. Use only
    /// to exclude paths from undo: failed or cancelled transfers can be listed.
    /// Matches `destinations` spelling for copies and `moved_pairs` targets for moves.
    pub replaced_roots: Vec<PathBuf>,
    /// Successfully prepared existing folders, including nested merges. These
    /// listings can change even when the only new entry is an empty directory.
    pub merged_directories: Vec<PathBuf>,
    /// Top-level merges with at least one published file, newly created child
    /// directory or actual source removal during a move. Each root counts once.
    pub merged_roots: usize,
    pub files_copied: usize,
    pub failures: usize,
    pub failed_items: Vec<ItemFailure>,
    /// A nonempty directory can remain without an individual file error.
    /// Keep these separate: skipped children are not transfer failures.
    pub retained_directories: Vec<ItemFailure>,
    pub first_error: Option<io::Error>,
    pub cancelled: bool,
}

/// Refuse existing top-level targets, links/reparse points, and recursive copies
/// before writing anything. A failure after preflight never triggers a retry via
/// another engine. Completed files remain on cancellation; partial files do not.
pub fn copy(sources: &[PathBuf], destination: &Path, progress: &Progress) -> io::Result<Summary> {
    copy_with_cache(sources, destination, progress, cache::CacheMode::Buffered)
}

/// Interactive, operation-local conflicts. The caller must display and answer
/// Progress::conflicts requests and use a fresh Progress for each operation;
/// cancellation never implies permission.
pub fn copy_with_conflicts(
    sources: &[PathBuf],
    destination: &Path,
    progress: &Progress,
) -> io::Result<Summary> {
    if progress.interactive_started.swap(true, Ordering::AcqRel) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Interactive copy requires a fresh Progress",
        ));
    }
    run(
        sources,
        destination,
        progress,
        cache::CacheMode::Buffered,
        true,
        false,
    )
}

/// Interactive movement. Completed moves are not undone on cancellation.
/// A fresh Progress is required; failed/skipped sources are never removed.
/// A single directory with an unused same-volume destination may be moved by
/// handle-based rename without enumerating its descendants.
pub fn move_with_conflicts(
    sources: &[PathBuf],
    destination: &Path,
    progress: &Progress,
) -> io::Result<Summary> {
    if progress.interactive_started.swap(true, Ordering::AcqRel) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Interactive transfer requires a fresh Progress",
        ));
    }
    #[cfg(not(windows))]
    return Err(io::ErrorKind::Unsupported.into());
    #[cfg(windows)]
    run(
        sources,
        destination,
        progress,
        cache::CacheMode::Buffered,
        true,
        true,
    )
}

fn copy_with_cache(
    sources: &[PathBuf],
    destination: &Path,
    progress: &Progress,
    cache: cache::CacheMode,
) -> io::Result<Summary> {
    run(sources, destination, progress, cache, false, false)
}

fn run(
    sources: &[PathBuf],
    destination: &Path,
    progress: &Progress,
    cache: cache::CacheMode,
    interactive: bool,
    moving: bool,
) -> io::Result<Summary> {
    let _run = progress.telemetry.run();
    let preparation_timer = progress
        .telemetry
        .measure(progress, telemetry::TimingStage::Preparation);
    let coordinator = progress.participant();
    if moving {
        progress
            .telemetry
            .set_move_strategy(MoveStrategy::Undetermined);
        moving::validate_selection(sources, destination, progress)?;
    }
    #[cfg(windows)]
    if moving {
        if let Some(summary) = moving::try_rename_single_directory(sources, destination, progress)?
        {
            progress
                .telemetry
                .set_move_strategy(MoveStrategy::FastDirectoryRename);
            drop(preparation_timer);
            progress.telemetry.set_phase(Phase::Transferring);
            return Ok(summary);
        }
    }
    if moving {
        progress.telemetry.set_move_strategy(MoveStrategy::PerEntry);
    }
    let mut plan = if moving {
        plan::build_move(sources, destination, progress)?
    } else if interactive {
        plan::build_interactive(sources, destination, progress)?
    } else {
        plan::build(sources, destination, progress)?
    };
    progress
        .total_files
        .store(plan.files.len(), Ordering::Relaxed);
    progress.total_bytes.store(plan.bytes, Ordering::Relaxed);
    let mut summary = Summary {
        items_skipped: progress.items_skipped.load(Ordering::Relaxed),
        replaced_roots: std::mem::take(&mut plan.replaced_roots),
        ..Summary::default()
    };
    for directory in &plan.directories {
        if !directories::prepare(directory, &plan.report, progress, &mut summary) {
            if moving {
                moving::report_paths(&plan, &mut summary);
            }
            return Ok(summary);
        }
    }

    drop(preparation_timer);
    progress.telemetry.set_phase(Phase::Profiling);
    #[allow(unused_mut)]
    let mut policy = profile::profile(sources, destination);
    #[cfg(test)]
    if let Some((workers, large)) = bench::WORKERS.get() {
        policy.info.workers = workers;
        policy.info.large_workers = large;
    }
    let workers = policy.info.workers.min(plan.files.len()).max(1);
    progress.telemetry.set_policy(PolicyInfo {
        workers,
        large_workers: policy.info.large_workers.min(workers),
        ..policy.info
    });
    progress.telemetry.set_phase(Phase::Transferring);
    progress.copying.store(true, Ordering::Relaxed);
    let next_small = AtomicUsize::new(0);
    let next_large = AtomicUsize::new(0);
    let failures = Mutex::new(Vec::new());
    let published = Mutex::new((Vec::new(), 0_usize));
    let moved_pairs = Mutex::new(Vec::new());
    let (small, large): (Vec<_>, Vec<_>) = plan
        .files
        .iter()
        .partition(|item| item.size < profile::LARGE_FILE_BYTES);
    #[cfg(not(test))]
    let small = ordering::alternate_folders(small);
    #[cfg(test)]
    let small = if bench::SPREAD.get() {
        ordering::alternate_folders(small)
    } else {
        small
    };
    drop(coordinator);
    std::thread::scope(|scope| {
        for worker in 0..workers {
            let small = &small;
            let large = &large;
            let next_small = &next_small;
            let next_large = &next_large;
            let failures = &failures;
            let published = &published;
            let moved_pairs = &moved_pairs;
            let policy = &policy;
            scope.spawn(move || {
                let _participant = progress.participant();
                // Reserve one worker for large files without exceeding the total
                // concurrency budget; all workers steal from the other queue.
                let queues = if worker == 0 {
                    [(large, next_large), (small, next_small)]
                } else {
                    [(small, next_small), (large, next_large)]
                };
                for (queue, next) in queues {
                    loop {
                        if progress.checkpoint().is_err() {
                            return;
                        }
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = queue.get(index) else {
                            break;
                        };
                        let Some(permit) = scheduler::global().acquire(
                            policy,
                            item.size >= profile::LARGE_FILE_BYTES,
                            progress,
                        ) else {
                            return;
                        };
                        let result = if moving {
                            moving::transfer(item, progress, Some(&permit), cache)
                        } else {
                            platform::copy_file_scheduled(item, progress, &permit, cache)
                                .map(|()| None)
                        };
                        match result {
                            Ok(retained_error) => {
                                progress.files_copied.fetch_add(1, Ordering::Relaxed);
                                if moving {
                                    if let Some(error) = retained_error {
                                        progress.sources_retained.fetch_add(1, Ordering::Relaxed);
                                        failures
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .push((&item.source, error));
                                    } else {
                                        progress.files_moved.fetch_add(1, Ordering::Relaxed);
                                        moved_pairs
                                            .lock()
                                            .unwrap_or_else(|e| e.into_inner())
                                            .push((item.source.clone(), item.destination.clone()));
                                    }
                                }
                                let (paths, changed_roots) =
                                    &mut *published.lock().unwrap_or_else(|e| e.into_inner());
                                paths.push(item.destination.clone());
                                if let Some(merges) = &item.merges {
                                    merges.record_change(changed_roots);
                                }
                            }
                            Err(_) if progress.cancel.load(Ordering::Relaxed) => return,
                            Err(error) => {
                                failures
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .push((&item.source, error));
                            }
                        }
                    }
                }
            });
        }
    });
    let (paths, changed_roots) = published.into_inner().unwrap_or_else(|e| e.into_inner());
    summary.destinations.extend(paths);
    summary.merged_roots += changed_roots;
    summary.files_copied = progress.files_copied.load(Ordering::Relaxed);
    for (source, error) in failures.into_inner().unwrap_or_else(|e| e.into_inner()) {
        summary.record_failure(plan.report.source(source), error);
    }
    summary.cancelled = progress.cancel.load(Ordering::Relaxed);
    summary.moved_pairs = moved_pairs.into_inner().unwrap_or_else(|e| e.into_inner());
    if moving && !summary.cancelled {
        moving::cleanup(&plan, progress, &mut summary);
    }
    summary.cancelled |= progress.is_cancelled();
    summary.files_moved = progress.files_moved.load(Ordering::Relaxed);
    summary.directories_moved = progress.directories_moved.load(Ordering::Relaxed);
    summary.sources_retained = progress.sources_retained.load(Ordering::Relaxed);
    if moving {
        moving::report_paths(&plan, &mut summary);
    }
    Ok(summary)
}

fn check_cancel(progress: &Progress) -> io::Result<()> {
    progress.checkpoint()
}

/// Benchmark-only overrides, read on the thread that starts the copy.
#[cfg(test)]
pub(crate) mod bench {
    use std::cell::Cell;
    thread_local! {
        /// `(workers, large_workers)` instead of the disk policy.
        pub(crate) static WORKERS: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
        /// Interleave small files across folders.
        pub(crate) static SPREAD: Cell<bool> = const { Cell::new(true) };
    }
}

#[cfg(all(test, windows))]
mod cache_comparison;
#[cfg(all(test, windows))]
mod parallel_benchmark;
#[cfg(test)]
mod tests;
