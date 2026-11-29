//! Directory security ids, read from the MFT as LocalSystem.

use std::time::{Duration, Instant};

use crate::volume_indices::VolumeIndexHandle;

const BATCH: usize = 4_096;

/// Read the security ids of `frns`. Directories whose id cannot be read are
/// left out; callers check those directly.
fn read_ids(drive: char, frns: &[u64]) -> Result<Vec<(u64, u32)>, String> {
    let volume = crate::usn_journal::open_volume(drive)?;
    let result = crate::mft_reader::query_mft_geometry_pub(volume).map(|record_size| {
        frns.iter()
            .filter_map(|&frn| {
                crate::mft_reader::read_dir_security_id(volume, frn, record_size)
                    .map(|id| (frn, id))
            })
            .collect()
    });
    crate::usn_journal::close_volume(volume);
    result
}

fn take_batch(handle: &VolumeIndexHandle, block: bool) -> Vec<u64> {
    let mut vol = if block {
        handle.write()
    } else {
        match handle.try_write() {
            Some(vol) => vol,
            None => return Vec::new(),
        }
    };
    if !vol.security_ids_seeded {
        let dirs: Vec<u64> = vol
            .records
            .iter()
            .filter(|(_, record)| record.is_dir())
            .map(|(frn, _)| *frn)
            .collect();
        vol.pending_security_ids.extend(dirs);
        vol.security_ids_seeded = true;
    }
    let batch: Vec<u64> = vol
        .pending_security_ids
        .iter()
        .take(BATCH)
        .copied()
        .collect();
    for frn in &batch {
        vol.pending_security_ids.remove(frn);
    }
    batch
}

/// Read queued security ids until the queue is empty or `budget` elapses.
/// With `block`, waits for the index lock (a client is waiting for the
/// result); otherwise yields to other writers. Returns the ids read.
pub(crate) fn fill_pending(
    drive: char,
    handle: &VolumeIndexHandle,
    budget: Option<Duration>,
    block: bool,
    stop: impl Fn() -> bool,
) -> usize {
    let started = Instant::now();
    let mut read = 0usize;
    while !stop() && budget.is_none_or(|budget| started.elapsed() < budget) {
        let batch = take_batch(handle, block);
        if batch.is_empty() {
            break;
        }
        match read_ids(drive, &batch) {
            Ok(ids) => {
                read += ids.len();
                handle.write().dir_security_ids.extend(ids);
            }
            Err(error) => {
                handle.write().pending_security_ids.extend(batch);
                eprintln!(
                    "[SCOPE] {drive}:\\ security id read deferred: {}",
                    crate::redact_paths(&error)
                );
                break;
            }
        }
    }
    read
}
