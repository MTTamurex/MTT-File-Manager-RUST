//! Confirms hardlink name sets queued by the USN parser against the MFT.
//!
//! Volume I/O runs without the index lock; only applying the results takes
//! the write lock, so folder-size readers are not blocked by disk reads.

use std::time::{Duration, Instant};

use crate::volume_indices::VolumeIndexHandle;
use crate::volume_lifecycle::VolumeStopSignal;

const LINK_REFRESH_BATCH_RECORDS: usize = 1_024;
/// Servicing (e.g. Windows Update) can queue tens of thousands of names at
/// once. Drain them in the same cycle, so a reboot right afterwards does not
/// drop the queue, but leave time for reading the journal.
const LINK_REFRESH_CYCLE_BUDGET: Duration = Duration::from_secs(2);

fn take_batch(handle: &VolumeIndexHandle) -> Vec<u64> {
    let Some(mut vol) = handle.try_write() else {
        return Vec::new();
    };
    let batch: Vec<u64> = vol
        .pending_link_refresh
        .iter()
        .take(LINK_REFRESH_BATCH_RECORDS)
        .copied()
        .collect();
    for frn in &batch {
        vol.pending_link_refresh.remove(frn);
    }
    batch
}

/// Returns `(changed, unresolved)`, or the read error after re-queueing.
fn refresh_batch(
    drive_letter: char,
    handle: &VolumeIndexHandle,
    shutdown: &VolumeStopSignal,
    batch: Vec<u64>,
) -> Result<(usize, usize), String> {
    let read = super::volume_io::with_volume(drive_letter, shutdown, |volume| {
        let record_size = crate::mft_reader::query_mft_geometry_pub(volume)?;
        let mut found = Vec::with_capacity(batch.len());
        for &frn in &batch {
            if shutdown.is_stopped() {
                return Err("Link refresh cancelled".to_string());
            }
            if let Some(links) = crate::mft_reader::read_file_links(volume, frn, record_size) {
                found.push((frn, links));
            }
        }
        Ok(found)
    });

    let found = match read {
        Ok(found) => found,
        Err(error) => {
            handle.write().pending_link_refresh.extend(batch);
            return Err(error);
        }
    };

    // Files deleted meanwhile or with unreadable name sets keep the
    // journal's view; a later change to them queues them again.
    let unresolved = batch.len() - found.len();
    let mut vol = handle.write();
    let changed = found
        .iter()
        .filter(|(frn, links)| vol.set_file_links(*frn, links))
        .count();
    Ok((changed, unresolved))
}

pub(super) fn refresh_pending_links(
    drive_letter: char,
    handle: &VolumeIndexHandle,
    shutdown: &VolumeStopSignal,
) {
    let started = Instant::now();
    let (mut checked, mut changed, mut unresolved) = (0usize, 0usize, 0usize);
    while started.elapsed() < LINK_REFRESH_CYCLE_BUDGET && !shutdown.is_stopped() {
        let batch = take_batch(handle);
        if batch.is_empty() {
            break;
        }
        let batch_len = batch.len();
        match refresh_batch(drive_letter, handle, shutdown, batch) {
            Ok((batch_changed, batch_unresolved)) => {
                checked += batch_len;
                changed += batch_changed;
                unresolved += batch_unresolved;
            }
            Err(error) => {
                if !shutdown.is_stopped() {
                    eprintln!(
                        "[USN] {}:\\ Hardlink refresh deferred: {}",
                        drive_letter,
                        crate::redact_paths(&error)
                    );
                }
                break;
            }
        }
    }

    if changed > 0 || unresolved > 0 {
        eprintln!(
            "[USN] {}:\\ Hardlink refresh checked={} changed={} unresolved={}",
            drive_letter, checked, changed, unresolved
        );
    }
}
