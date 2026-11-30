//! Directory security ids, read from the MFT as LocalSystem.

use std::time::{Duration, Instant};

use crate::file_index::VolumeIndex;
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

/// Queue, once per index, every directory whose id was not restored.
pub(crate) fn seed(vol: &mut VolumeIndex) {
    if vol.security_ids_seeded {
        return;
    }
    let dirs: Vec<u64> = vol
        .records
        .iter()
        .filter(|(frn, record)| record.is_dir() && !vol.dir_security_ids.contains_key(frn))
        .map(|(frn, _)| *frn)
        .collect();
    vol.pending_security_ids.extend(dirs);
    vol.security_ids_seeded = true;
}

/// (read, total) while a client request waits for ids to be read.
pub(crate) fn progress(vol: &VolumeIndex) -> Option<(u64, u64)> {
    let pending = vol.pending_security_ids.len();
    if !vol.security_ids_filling || pending == 0 {
        return None;
    }
    let total = vol.security_ids_queued.max(pending);
    Some(((total - pending) as u64, total as u64))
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
    seed(&mut vol);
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
/// result, and progress is reported); otherwise yields to other writers.
/// Returns the ids read.
pub(crate) fn fill_pending(
    drive: char,
    handle: &VolumeIndexHandle,
    budget: Option<Duration>,
    block: bool,
    stop: impl Fn() -> bool,
) -> usize {
    if block {
        let mut vol = handle.write();
        seed(&mut vol);
        vol.security_ids_queued = vol.pending_security_ids.len();
        vol.security_ids_filling = vol.security_ids_queued > 0;
    }
    let read = fill_batches(drive, handle, budget, block, stop);
    if block {
        let mut vol = handle.write();
        vol.security_ids_filling = false;
        vol.security_ids_queued = 0;
    }
    read
}

fn fill_batches(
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
                let mut vol = handle.write();
                vol.dir_security_ids.extend(ids);
                // Persist a completed fill so the next start restores it.
                if vol.pending_security_ids.is_empty() {
                    vol.binary_dirty = true;
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_is_seeded_only_with_directories_lacking_an_id() {
        let mut index = VolumeIndex::empty('C');
        assert!(index.insert_record(5, "", 5, true, false));
        assert!(index.insert_record(10, "restored", 5, true, false));
        assert!(index.insert_record(11, "new", 5, true, false));
        assert!(index.insert_record(20, "file.txt", 10, false, false));
        index.dir_security_ids.extend([(5, 1), (10, 2)]);
        let handle = crate::volume_indices::handle_from(index);

        assert_eq!(take_batch(&handle, true), vec![11]);
        assert!(take_batch(&handle, true).is_empty());
    }

    #[test]
    fn progress_counts_directories_taken_from_the_queue() {
        let mut index = VolumeIndex::empty('C');
        assert!(index.insert_record(5, "", 5, true, false));
        for frn in 100..100 + BATCH as u64 + 10 {
            assert!(index.insert_record(frn, &format!("d{frn}"), 5, true, false));
        }
        seed(&mut index);
        let total = BATCH as u64 + 11;
        assert_eq!(progress(&index), None, "background queues are not reported");
        index.security_ids_queued = total as usize;
        index.security_ids_filling = true;
        assert_eq!(progress(&index), Some((0, total)));
        let handle = crate::volume_indices::handle_from(index);

        assert_eq!(take_batch(&handle, true).len(), BATCH);
        assert_eq!(progress(&handle.read()), Some((BATCH as u64, total)));
        assert_eq!(take_batch(&handle, true).len(), 11);
        assert_eq!(progress(&handle.read()), None);
    }

    #[test]
    fn blocking_fill_clears_progress_even_when_reading_fails() {
        // Drive '#' cannot be opened, so the read fails and is deferred.
        let mut index = VolumeIndex::empty('#');
        assert!(index.insert_record(5, "", 5, true, false));
        let handle = crate::volume_indices::handle_from(index);
        assert_eq!(fill_pending('#', &handle, None, true, || false), 0);
        let vol = handle.read();
        assert!(!vol.security_ids_filling);
        assert_eq!(vol.pending_security_ids.len(), 1);
        assert_eq!(progress(&vol), None);
    }
}
