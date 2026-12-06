//! Stop Shell before an unrecyclable deletion. A separate, explicit MTT answer
//! is required before attempting the remaining contents of that root directly.
use crate::infrastructure::copy_engine::CopyOperation;
use crate::infrastructure::delete_engine::recycle::direct::{Direct, DirectRecycler};
use crate::infrastructure::delete_engine::{
    confirmation::Kind, permanent, recycle, RemovalObserver,
};
use crate::infrastructure::windows::recycle_bin::ComApartmentGuard;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use windows::Win32::Foundation::HWND;

const RECYCLE_BATCH_SIZE: usize = 128;
/// Shell spends most of each recycle waiting on disk; independent operations
/// overlap. Measured on one volume: 4 workers took about half the time of 1.
const RECYCLE_WORKERS: usize = 4;
/// Smaller rounds gain only milliseconds, so they keep a single Shell operation.
const PARALLEL_MIN_ITEMS: usize = 2 * RECYCLE_BATCH_SIZE;

pub(super) fn run(
    paths: &[PathBuf],
    hwnd: HWND,
    operation: &Arc<CopyOperation>,
    observer: RemovalObserver,
    confirm: &impl Fn(&CopyOperation, Kind, &[PathBuf]) -> bool,
    direct: bool,
) -> bool {
    // HWND is not Send; the owner handle is only passed back to Shell.
    let owner = hwnd.0 as usize;
    let direct = direct.then(DirectRecycler::new);
    run_with_recycler(
        paths,
        operation,
        observer,
        confirm,
        move |paths, operation, observer| {
            let shell_paths = match &direct {
                Some(direct) => match recycle_directly(direct, paths, &operation, &observer) {
                    Ok(rest) => rest,
                    Err(cancelled) => return Ok(cancelled),
                },
                None => paths.to_vec(),
            };
            if shell_paths.is_empty() {
                return Ok(recycle::BatchOutcome::default());
            }
            // Parallel workers need their own apartment; on the calling thread
            // this only balances an existing initialization.
            let _com = ComApartmentGuard::init_sta_best_effort();
            let outcome = recycle::delete(&shell_paths, HWND(owner as _), operation, observer);
            if let Some(direct) = &direct {
                direct.invalidate(&shell_paths);
            }
            outcome
        },
    )
}

/// Recycles what it can directly, reported exactly as Shell removals are,
/// and returns the rest for Shell. Cancellation leaves the rest untouched.
fn recycle_directly(
    direct: &DirectRecycler,
    paths: &[PathBuf],
    operation: &CopyOperation,
    observer: &RemovalObserver,
) -> Result<Vec<PathBuf>, recycle::BatchOutcome> {
    let progress = operation.deletion.as_ref().unwrap();
    let is_cancelled = || operation.progress.is_cancelled();
    let mut shell_paths = Vec::new();
    for (index, path) in paths.iter().enumerate() {
        progress.set_current(Some(path));
        match direct.try_recycle(path, &is_cancelled) {
            Direct::Recycled => {
                progress.recycled();
                observer(path);
            }
            Direct::UseShell => shell_paths.push(path.clone()),
            Direct::Cancelled => {
                shell_paths.extend_from_slice(&paths[index..]);
                return Err(recycle::BatchOutcome {
                    pending: shell_paths,
                    cancelled: true,
                    ..Default::default()
                });
            }
        }
    }
    Ok(shell_paths)
}

/// Split the next round into Shell batches, in selection order.
fn next_round(pending: &mut VecDeque<PathBuf>) -> Vec<Vec<PathBuf>> {
    let workers = if pending.len() >= PARALLEL_MIN_ITEMS {
        RECYCLE_WORKERS
    } else {
        1
    };
    let count = pending.len().min(workers * RECYCLE_BATCH_SIZE);
    let per_batch = count.div_ceil(workers).max(1);
    let round: Vec<_> = pending.drain(..count).collect();
    round.chunks(per_batch).map(<[PathBuf]>::to_vec).collect()
}

fn recycle_round(
    batches: &[Vec<PathBuf>],
    operation: &Arc<CopyOperation>,
    observer: &RemovalObserver,
    recycle: &(impl Fn(
        &[PathBuf],
        Arc<CopyOperation>,
        RemovalObserver,
    ) -> windows::core::Result<recycle::BatchOutcome>
          + Sync),
) -> Vec<windows::core::Result<recycle::BatchOutcome>> {
    if let [batch] = batches {
        return vec![recycle(batch, operation.clone(), observer.clone())];
    }
    std::thread::scope(|scope| {
        let workers: Vec<_> = batches
            .iter()
            .map(|batch| scope.spawn(|| recycle(batch, operation.clone(), observer.clone())))
            .collect();
        workers
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|_| Err(windows::Win32::Foundation::E_UNEXPECTED.into()))
            })
            .collect()
    })
}

/// Workers only submit items to Shell. Consent, permanent fallback, failure
/// accounting and retries stay on this thread, one outcome at a time.
fn run_with_recycler(
    paths: &[PathBuf],
    operation: &Arc<CopyOperation>,
    observer: RemovalObserver,
    confirm: &impl Fn(&CopyOperation, Kind, &[PathBuf]) -> bool,
    recycle: impl Fn(
            &[PathBuf],
            Arc<CopyOperation>,
            RemovalObserver,
        ) -> windows::core::Result<recycle::BatchOutcome>
        + Sync,
) -> bool {
    let progress = operation.deletion.as_ref().unwrap();
    let mut pending: VecDeque<_> = paths.iter().cloned().collect();
    while !pending.is_empty() {
        if operation.progress.is_cancelled() {
            return false;
        }

        let batches = next_round(&mut pending);
        let round_size: usize = batches.iter().map(Vec::len).sum();
        let failures_before = progress.failures.load(Ordering::Relaxed);
        let results = recycle_round(&batches, operation, &observer, &recycle);
        let mut outcomes = Vec::with_capacity(results.len());
        for result in results {
            match result {
                Ok(outcome) => outcomes.push(outcome),
                Err(_) => {
                    if !operation.progress.is_cancelled() {
                        progress.failed();
                    }
                    return false;
                }
            }
        }
        if outcomes.iter().any(|outcome| outcome.cancelled) || operation.progress.is_cancelled() {
            operation.progress.cancel();
            return false;
        }
        if outcomes.iter().any(|outcome| outcome.fatal) {
            let failures_after = progress.failures.load(Ordering::Relaxed);
            if failures_after == failures_before {
                progress.failed();
            }
            return false;
        }

        let callback_failures = progress
            .failures
            .load(Ordering::Relaxed)
            .saturating_sub(failures_before) as usize;
        for path in outcomes.iter().flat_map(|outcome| &outcome.unavailable) {
            progress.permanent_phase.store(false, Ordering::Relaxed);
            if !confirm(
                operation,
                Kind::RecycleUnavailable,
                std::slice::from_ref(path),
            ) || operation.progress.is_cancelled()
            {
                operation.progress.cancel();
                return false;
            }
            progress.permanent_phase.store(true, Ordering::Relaxed);
            progress
                .used_permanent_fallback
                .store(true, Ordering::Relaxed);
            let fallback = permanent::delete_with_observer(path, operation, &observer);
            progress.permanent_phase.store(false, Ordering::Relaxed);
            if let Err(error) = fallback {
                if error.kind() == std::io::ErrorKind::Interrupted {
                    operation.progress.cancel();
                    return false;
                }
                progress.failed();
            }
        }

        let failed: usize = outcomes.iter().map(|outcome| outcome.failed.len()).sum();
        for _ in callback_failures..failed {
            progress.failed();
        }

        let unavailable = outcomes
            .iter()
            .any(|outcome| !outcome.unavailable.is_empty());
        let retried: usize = outcomes.iter().map(|outcome| outcome.pending.len()).sum();
        if retried == round_size && !unavailable && failed == 0 {
            progress.failed();
            return false;
        }
        for path in outcomes
            .into_iter()
            .rev()
            .flat_map(|outcome| outcome.pending.into_iter().rev())
        {
            pending.push_front(path);
        }
    }
    !operation.progress.is_cancelled()
}

#[cfg(test)]
mod measurements;
#[cfg(test)]
mod tests;
