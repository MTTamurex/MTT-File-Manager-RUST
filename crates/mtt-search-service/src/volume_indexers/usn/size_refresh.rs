use std::sync::Arc;
use std::thread::JoinHandle;

use crate::indexing_progress::IndexingProgress;
use crate::volume_indices::VolumeIndexHandle;
use crate::volume_lifecycle::VolumeStopSignal;

fn apply_sizes(
    index: &mut crate::file_index::VolumeIndex,
    updates: &[(u64, crate::file_index::FileMetrics)],
    should_stop: impl Fn() -> bool,
) -> Option<u64> {
    let mut applied = 0;
    let now = std::time::Instant::now();
    // Every size changes: dropping all cached totals once is cheaper than
    // invalidating each file's ancestors.
    index.clear_totals();
    for (position, (frn, metrics)) in updates.iter().enumerate() {
        if position.is_multiple_of(1024) && should_stop() {
            return None;
        }
        // The journal may have observed a write/create while the raw MFT pass
        // was running. Its pending live query must win over this older sample.
        if index.pending_size_refresh.contains(frn) {
            continue;
        }
        applied += u64::from(index.update_file_metrics(*frn, *metrics, now));
    }
    if should_stop() {
        return None;
    }
    index.binary_dirty |= !index.sizes_loaded;
    index.sizes_loaded = true;
    Some(applied)
}

#[cfg(test)]
mod tests;

/// Waits before each retry of a failed size load. A failure used to be final
/// until the service restarted, leaving the volume without folder sizes.
/// Retries recover from transient causes (a locked or busy volume) without a
/// restart; while waiting, folder queries answer "Sizes unavailable", and
/// after the last retry the failure stays final.
const SIZE_LOAD_RETRY_DELAYS: [std::time::Duration; 5] = [
    std::time::Duration::from_secs(60),
    std::time::Duration::from_secs(2 * 60),
    std::time::Duration::from_secs(5 * 60),
    std::time::Duration::from_secs(10 * 60),
    std::time::Duration::from_secs(20 * 60),
];

enum SizePass {
    Loaded,
    Failed,
    Stopped,
}

pub(super) fn spawn_background_size_refresh(
    drive_letter: char,
    bg_handle: VolumeIndexHandle,
    indexing_progress: Arc<IndexingProgress>,
    stop: VolumeStopSignal,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut retries = SIZE_LOAD_RETRY_DELAYS.iter();
        loop {
            let is_retry = retries.len() < SIZE_LOAD_RETRY_DELAYS.len();
            match run_size_pass(
                drive_letter,
                &bg_handle,
                &indexing_progress,
                &stop,
                is_retry,
            ) {
                SizePass::Loaded | SizePass::Stopped => return,
                SizePass::Failed => {}
            }
            let Some(delay) = retries.next() else {
                eprintln!(
                    "[MFT-SIZE] {}:\\ Size load retries exhausted, keeping sizes unloaded",
                    drive_letter
                );
                return;
            };
            eprintln!(
                "[MFT-SIZE] {}:\\ Retrying size load in {}s",
                drive_letter,
                delay.as_secs()
            );
            // No operation guard or build permit is held while waiting.
            if stop.wait_or_stop(*delay) || bg_handle.read().sizes_loaded {
                return;
            }
        }
    })
}

fn run_size_pass(
    drive_letter: char,
    bg_handle: &VolumeIndexHandle,
    indexing_progress: &IndexingProgress,
    stop: &VolumeStopSignal,
    is_retry: bool,
) -> SizePass {
    if stop.is_stopped() {
        return SizePass::Stopped;
    }
    let _active_operation =
        crate::memory_trim::begin_active_operation("background MFT size extraction");
    let Some(_build_permit) = super::super::wait_for_index_build(stop) else {
        return SizePass::Stopped;
    };
    if is_retry {
        let mut vol = bg_handle.write();
        // Loaded by another path (disk analysis) while this retry waited. The
        // first pass always runs: it also repairs stale cached sizes.
        if vol.sizes_loaded {
            return SizePass::Loaded;
        }
        // Loading again only now that the read starts: while the build permit
        // was pending, clients kept seeing "Sizes unavailable" instead of a
        // "Sizes not loaded" they would wait on.
        vol.size_load_failed = false;
    }
    crate::memory_trim::log_process_memory(&format!(
        "{}:\\ before background MFT size extraction",
        drive_letter
    ));
    eprintln!(
        "[MFT-SIZE] {}:\\ Background size extraction via sizes-only MFT read...",
        drive_letter,
    );
    let start = std::time::Instant::now();
    crate::startup_trace::event(Some(drive_letter), "full_size_pass_started", &[]);
    let files_indexed = bg_handle.read().records.len() as u64;
    let bulk_result = super::volume_io::with_volume(drive_letter, stop, |bg_volume| {
        crate::mft_reader::read_mft_sizes_bulk(
            bg_volume,
            drive_letter,
            |done, total| {
                indexing_progress.update(
                    drive_letter,
                    "scanning",
                    files_indexed,
                    "loading_sizes",
                    Some(done),
                    Some(total),
                );
            },
            || stop.is_stopped(),
        )
    });
    if stop.is_stopped() {
        return SizePass::Stopped;
    }

    let outcome = match bulk_result {
        Ok(size_updates) => {
            let mut applied = 0u64;
            loop {
                if stop.is_stopped() {
                    return SizePass::Stopped;
                }
                if let Some(mut vol) =
                    bg_handle.try_write_for(std::time::Duration::from_millis(250))
                {
                    vol.records.prepare_bulk_mutation(size_updates.len());
                    let Some(count) = apply_sizes(&mut vol, &size_updates, || stop.is_stopped())
                    else {
                        return SizePass::Stopped;
                    };
                    applied += count;
                    break;
                }
            }
            eprintln!(
                "[MFT-SIZE] {}:\\ Bulk size extraction complete: {} sizes updated in {:.2}s",
                drive_letter,
                applied,
                start.elapsed().as_secs_f64()
            );
            if stop.is_stopped() {
                return SizePass::Stopped;
            }
            super::persistence::flush_binary_snapshot_if_dirty(bg_handle, drive_letter);
            bg_handle.read().warm_totals();
            crate::startup_trace::event(
                Some(drive_letter),
                "full_size_pass_finished",
                &[
                    ("elapsed_ms", start.elapsed().as_millis() as u64),
                    ("applied", applied),
                ],
            );
            SizePass::Loaded
        }
        Err(e) => {
            eprintln!(
                "[MFT-SIZE] {}:\\ Bulk size extraction failed: {}, keeping sizes unloaded",
                drive_letter, e
            );
            // Nothing is loading until the next retry; clients must not wait.
            bg_handle.write().size_load_failed = true;
            SizePass::Failed
        }
    };

    crate::memory_trim::request_trim(format!("{}:\\ background size extraction", drive_letter));
    crate::memory_trim::log_process_memory(&format!(
        "{}:\\ after background MFT size extraction",
        drive_letter
    ));
    indexing_progress.clear(drive_letter);
    outcome
}
