use std::sync::Arc;

use crate::index_db;
use crate::usn_journal::UsnJournalInfo;
use crate::volume_indices::VolumeIndexHandle;
use crate::volume_lifecycle::VolumeStopSignal;

use super::persistence::{
    flush_binary_snapshot_if_dirty, persist_pending_snapshot, take_pending_snapshot,
    SIZE_REFRESH_BATCH_RECORDS,
};

const INCREMENTAL_APPLY_RETRY_ATTEMPTS: usize = 3;
const INCREMENTAL_APPLY_RETRY_SLEEP: std::time::Duration = std::time::Duration::from_millis(35);
const INCREMENTAL_WRITE_FALLBACK_TIMEOUT: std::time::Duration =
    std::time::Duration::from_millis(60);
const INCREMENTAL_CONTENTION_LOG_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

const SECURITY_ID_CYCLE_BUDGET: std::time::Duration = std::time::Duration::from_secs(1);
/// Longest wait for the size, link and security id refreshes while the
/// reader drains a busy journal.
const MAINTENANCE_MAX_DEFER: std::time::Duration = std::time::Duration::from_secs(2);

/// Whether the size, link and security id refreshes run this cycle. While
/// the reader is `behind`, folder sizes are answered `Index refresh pending`:
/// the refreshes wait for it to catch up, so that state does not also last
/// through them, but at most `MAINTENANCE_MAX_DEFER` at a time, so they still
/// run under a journal that never goes quiet.
fn maintenance_due(
    behind: bool,
    behind_since: &mut Option<std::time::Instant>,
    now: std::time::Instant,
) -> bool {
    if !behind {
        *behind_since = None;
        return true;
    }
    let since = *behind_since.get_or_insert(now);
    if now.saturating_duration_since(since) < MAINTENANCE_MAX_DEFER {
        return false;
    }
    // Run once while still behind, then wait again.
    *behind_since = Some(now);
    true
}

fn next_journal_poll_delay(previous_usn: i64, current_usn: i64) -> std::time::Duration {
    if current_usn > previous_usn {
        // A read is limited to one buffer, not the entire pending journal.
        // Drain subsequent buffers before returning to the idle poll interval.
        std::time::Duration::ZERO
    } else {
        std::time::Duration::from_secs(2)
    }
}

fn apply_incremental_records(
    index: &mut crate::file_index::VolumeIndex,
    records: &[u8],
    new_usn: i64,
    current_usn: &mut i64,
) -> Result<(), String> {
    // Set this before parsing: even a partially applied failed batch is not a
    // complete snapshot. Clear it only after a successful read reaches the tail.
    index.journal_refresh_in_progress = true;
    crate::usn_journal::parse_usn_records(records, index, &mut 0, true)?;
    index.journal_refresh_in_progress = new_usn > *current_usn;
    // Even a buffer without tracked changes advances the replay checkpoint.
    index.binary_dirty |= index.last_usn != new_usn;
    index.last_usn = new_usn;
    *current_usn = new_usn;
    Ok(())
}

fn apply_metrics(
    index: &mut crate::file_index::VolumeIndex,
    updates: &[(u64, crate::file_index::FileMetrics)],
    mut unresolved: Vec<u64>,
) {
    let now = std::time::Instant::now();
    // Resolving a saved retry changes snapshot state even if its size is unchanged.
    index.binary_dirty |= !updates.is_empty();
    for (frn, metrics) in updates {
        if !index.update_file_metrics(*frn, *metrics, now) && metrics.logical_size == 0 {
            // Confirming a genuine zero replaces a provisional zero. An
            // older in-flight repair must not write its measurement over it.
            if let Some(record) = index.records.get(frn).filter(|r| !r.is_dir()) {
                index.mark_record_parents(*frn, record.parent_ref, now);
            }
        }
    }
    let retries = unresolved.len();
    unresolved.retain(|frn| index.records.get(frn).is_some_and(|r| !r.is_dir()));
    index.binary_dirty |= retries != unresolved.len();
    index.pending_size_refresh.extend(unresolved);
    index.size_refresh_in_progress = false;
}

pub(super) fn run_incremental(
    drive_letter: char,
    mut current_usn: i64,
    journal_info: UsnJournalInfo,
    handle: VolumeIndexHandle,
    db: Arc<index_db::IndexDb>,
    shutdown: VolumeStopSignal,
) {
    let mut last_persist = std::time::Instant::now();
    let mut contention_retries = 0u64;
    let mut contention_applied_after_retry = 0u64;
    let mut contention_skipped_cycles = 0u64;
    let mut last_contention_log = std::time::Instant::now();
    let mut poll_delay = std::time::Duration::from_secs(2);
    let mut behind_since = None;

    'incremental: loop {
        if shutdown.wait_or_stop(poll_delay) {
            break;
        }

        let previous_usn = current_usn;
        match super::volume_io::with_volume(drive_letter, &shutdown, |volume_handle| {
            crate::usn_journal::read_usn_buffer(volume_handle, &journal_info, current_usn)
        }) {
            Ok(Some((buffer, bytes_returned, new_usn))) => {
                let _trim_exclusion = crate::memory_trim::begin_trim_exclusion();
                let mut applied = false;
                let mut parse_failed = false;
                let mut attempt = 0usize;
                while attempt < INCREMENTAL_APPLY_RETRY_ATTEMPTS {
                    match handle.try_write() {
                        Some(mut vol_index) => {
                            let parse_result = apply_incremental_records(
                                &mut vol_index,
                                &buffer[8..bytes_returned as usize],
                                new_usn,
                                &mut current_usn,
                            );
                            match parse_result {
                                Ok(()) => {
                                    applied = true;
                                    if attempt > 0 {
                                        contention_applied_after_retry += 1;
                                    }
                                }
                                Err(e) => {
                                    parse_failed = true;
                                    eprintln!(
                                        "[USN] {}:\\ Incremental apply failed: {}",
                                        drive_letter, e
                                    );
                                }
                            }
                            break;
                        }
                        None => {
                            attempt += 1;
                            if attempt < INCREMENTAL_APPLY_RETRY_ATTEMPTS {
                                contention_retries += 1;
                                if shutdown.wait_or_stop(INCREMENTAL_APPLY_RETRY_SLEEP) {
                                    break;
                                }
                            }
                        }
                    }
                }

                if !applied && !parse_failed {
                    match handle.try_write_for(INCREMENTAL_WRITE_FALLBACK_TIMEOUT) {
                        Some(mut vol_index) => {
                            let parse_result = apply_incremental_records(
                                &mut vol_index,
                                &buffer[8..bytes_returned as usize],
                                new_usn,
                                &mut current_usn,
                            );
                            match parse_result {
                                Ok(()) => {}
                                Err(e) => eprintln!(
                                    "[USN] {}:\\ Incremental apply failed: {}",
                                    drive_letter, e
                                ),
                            }
                        }
                        None => contention_skipped_cycles += 1,
                    }
                }
            }
            Ok(None) => {
                if let Some(mut index) = handle.try_write_for(INCREMENTAL_WRITE_FALLBACK_TIMEOUT) {
                    index.journal_refresh_in_progress = false;
                }
            }
            Err(e) => eprintln!(
                "[USN] {}:\\ Incremental read error: {}",
                drive_letter,
                crate::redact_paths(&e)
            ),
        }

        poll_delay = next_journal_poll_delay(previous_usn, current_usn);

        if shutdown.is_stopped() {
            break 'incremental;
        }

        if !maintenance_due(
            poll_delay.is_zero(),
            &mut behind_since,
            std::time::Instant::now(),
        ) {
            continue 'incremental;
        }

        {
            let pending_frns: Vec<u64> = match handle.try_write() {
                Some(mut vol) => {
                    if vol.sizes_loaded && !vol.pending_size_refresh.is_empty() {
                        let pending: Vec<u64> = vol
                            .pending_size_refresh
                            .iter()
                            .take(SIZE_REFRESH_BATCH_RECORDS)
                            .copied()
                            .collect();
                        for frn in &pending {
                            vol.pending_size_refresh.remove(frn);
                        }
                        vol.size_refresh_in_progress = true;
                        pending
                    } else {
                        Vec::new()
                    }
                }
                None => Vec::new(),
            };

            if !pending_frns.is_empty() {
                let _trim_exclusion = crate::memory_trim::begin_trim_exclusion();
                let metrics =
                    super::volume_io::with_volume(drive_letter, &shutdown, |volume_handle| {
                        let geometry = crate::mft_reader::query_record_geometry(volume_handle)?;
                        let mut size_updates = Vec::with_capacity(pending_frns.len());
                        let mut unresolved_frns = Vec::new();
                        for &frn in &pending_frns {
                            if shutdown.is_stopped() {
                                return Err("Size refresh cancelled".to_string());
                            }
                            if let Some(metrics) = crate::mft_reader::read_single_file_metrics(
                                volume_handle,
                                frn,
                                geometry,
                            ) {
                                size_updates.push((frn, metrics));
                            } else {
                                unresolved_frns.push(frn);
                            }
                        }
                        Ok((size_updates, unresolved_frns))
                    });
                if let Ok((size_updates, unresolved_frns)) = metrics {
                    if shutdown.is_stopped() {
                        let mut vol = handle.write();
                        vol.pending_size_refresh
                            .extend(pending_frns.iter().copied());
                        vol.size_refresh_in_progress = false;
                        break 'incremental;
                    }

                    if !size_updates.is_empty() || !unresolved_frns.is_empty() {
                        let mut applied_updates = false;
                        if let Some(mut vol) =
                            handle.try_write_for(INCREMENTAL_WRITE_FALLBACK_TIMEOUT)
                        {
                            apply_metrics(&mut vol, &size_updates, unresolved_frns);
                            applied_updates = true;
                        }

                        if !applied_updates {
                            let mut vol = handle.write();
                            vol.pending_size_refresh.extend(pending_frns);
                            vol.size_refresh_in_progress = false;
                        }
                    }
                } else {
                    let mut vol = handle.write();
                    vol.pending_size_refresh.extend(pending_frns);
                    vol.size_refresh_in_progress = false;
                }
            }
        }

        if shutdown.is_stopped() {
            break 'incremental;
        }
        super::link_refresh::refresh_pending_links(drive_letter, &handle, &shutdown);
        // Warm the directory security ids that per-user access scopes need,
        // so Disk Analysis and folder-size requests do not open directories
        // whose id is missing.
        {
            let shutdown = shutdown.clone();
            crate::access_scope::fill_security_ids_in_background(
                drive_letter,
                &handle,
                SECURITY_ID_CYCLE_BUDGET,
                move || shutdown.is_stopped(),
            );
        }

        if last_contention_log.elapsed() >= INCREMENTAL_CONTENTION_LOG_INTERVAL {
            if contention_retries > 0
                || contention_applied_after_retry > 0
                || contention_skipped_cycles > 0
            {
                eprintln!(
                    "[USN] {}:\\ Incremental lock contention: retries={}, applied_after_retry={}, skipped_cycles={}",
                    drive_letter,
                    contention_retries,
                    contention_applied_after_retry,
                    contention_skipped_cycles
                );
                contention_retries = 0;
                contention_applied_after_retry = 0;
                contention_skipped_cycles = 0;
            }
            last_contention_log = std::time::Instant::now();
        }

        if last_persist.elapsed() > std::time::Duration::from_secs(300) {
            let _trim_exclusion = crate::memory_trim::begin_trim_exclusion();
            match take_pending_snapshot(&handle) {
                Ok(snapshot) => {
                    persist_pending_snapshot(db.as_ref(), &handle, drive_letter, snapshot);
                }
                Err(error) => eprintln!(
                    "[USN] {}:\\ Refusing invalid persistence snapshot: {}",
                    drive_letter,
                    crate::redact_paths(&error)
                ),
            }
            last_persist = std::time::Instant::now();

            {
                let mut vol = handle.write();
                vol.prune_old_modifications(std::time::Duration::from_secs(
                    mtt_search_protocol::PATH_MODIFICATION_RETENTION_SECS.into(),
                ));
                vol.dir_modified_at.shrink_to_fit();
            }

            flush_binary_snapshot_if_dirty(&handle, drive_letter);
        }
    }

    if contention_retries > 0 || contention_applied_after_retry > 0 || contention_skipped_cycles > 0
    {
        eprintln!(
            "[USN] {}:\\ Final incremental contention stats: retries={}, applied_after_retry={}, skipped_cycles={}",
            drive_letter,
            contention_retries,
            contention_applied_after_retry,
            contention_skipped_cycles
        );
    }

    if shutdown.was_requested() {
        eprintln!(
            "[USN] {}:\\ Releasing volume at the last durable checkpoint; pending journal changes will be replayed on return",
            drive_letter
        );
        return;
    }

    match take_pending_snapshot(&handle) {
        Ok(final_snapshot) => {
            let _ = persist_pending_snapshot(db.as_ref(), &handle, drive_letter, final_snapshot);
        }
        Err(error) => eprintln!(
            "[USN] {}:\\ Refusing invalid final persistence snapshot: {}",
            drive_letter,
            crate::redact_paths(&error)
        ),
    }
    flush_binary_snapshot_if_dirty(&handle, drive_letter);

    eprintln!("[USN] {}:\\ Indexer stopped", drive_letter);
}

#[cfg(test)]
#[path = "incremental_tests.rs"]
mod tests;
