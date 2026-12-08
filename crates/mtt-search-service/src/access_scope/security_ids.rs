//! Directory security ids, read from the MFT as LocalSystem.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::file_index::VolumeIndex;
use crate::volume_indices::VolumeIndexHandle;

const BATCH: usize = 4_096;
/// From this many queued directories, one sequential MFT pass is far cheaper
/// than a seek per directory (hours on large hard disks).
const SEQUENTIAL_MIN: usize = BATCH;

/// One blocking fill per volume: a second caller waits and then finds the
/// queue already read instead of starting another pass over the same disk.
fn fill_lock(drive: char) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<char, Arc<Mutex<()>>>>> = OnceLock::new();
    LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .entry(drive)
        .or_default()
        .clone()
}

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
    if !vol.security_ids_filling {
        return None;
    }
    if let Some(scan) = vol.security_ids_scan {
        return Some(scan);
    }
    let pending = vol.pending_security_ids.len();
    if pending == 0 {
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
/// result, and progress is reported); otherwise yields to other writers and
/// only reads the few directories queued by later changes. Returns the ids
/// read.
pub(crate) fn fill_pending(
    drive: char,
    handle: &VolumeIndexHandle,
    budget: Option<Duration>,
    block: bool,
    stop: impl Fn() -> bool,
) -> usize {
    if !block {
        let vol = handle.read();
        if vol.security_ids_filling
            || !vol.security_ids_seeded
            || vol.pending_security_ids.len() >= SEQUENTIAL_MIN
        {
            return 0;
        }
        drop(vol);
        return fill_batches(drive, handle, budget, false, stop);
    }

    let lock = fill_lock(drive);
    let _fill = lock.lock().unwrap_or_else(|poison| poison.into_inner());
    let queued = {
        let mut vol = handle.write();
        seed(&mut vol);
        vol.security_ids_queued = vol.pending_security_ids.len();
        vol.security_ids_filling = vol.security_ids_queued > 0;
        vol.security_ids_queued
    };
    let mut read = 0;
    if queued >= SEQUENTIAL_MIN {
        read += fill_sequential(drive, handle, &stop);
    }
    read += fill_batches(drive, handle, budget, true, &stop);
    let mut vol = handle.write();
    vol.security_ids_filling = false;
    vol.security_ids_queued = 0;
    vol.security_ids_scan = None;
    read
}

/// Store ids read for directories taken from the queue. A directory queued
/// again meanwhile (its security changed, or its FRN was reused) keeps no id
/// until it is read again; a deleted one gets none.
/// Reads missing security ids for the journal loop without delaying it: a
/// small queue within `budget` on the calling thread, a large one (bulk
/// directory creation) on a background thread. Otherwise a large queue would
/// wait for the next full scope build.
pub(crate) fn fill_in_background(
    drive: char,
    handle: &VolumeIndexHandle,
    budget: Duration,
    stop: impl Fn() -> bool + Send + 'static,
) -> usize {
    let large = {
        let vol = handle.read();
        vol.security_ids_seeded
            && !vol.security_ids_filling
            && vol.pending_security_ids.len() >= SEQUENTIAL_MIN
    };
    if !large {
        return fill_pending(drive, handle, Some(budget), false, stop);
    }
    start_drain(drive, handle, stop);
    0
}

fn draining() -> &'static Mutex<HashSet<char>> {
    static DRAINING: OnceLock<Mutex<HashSet<char>>> = OnceLock::new();
    DRAINING.get_or_init(Default::default)
}

fn start_drain(drive: char, handle: &VolumeIndexHandle, stop: impl Fn() -> bool + Send + 'static) {
    if !draining()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(drive)
    {
        return;
    }
    let handle = handle.clone();
    let spawned = std::thread::Builder::new()
        .name(format!("security-ids-{drive}"))
        .spawn(move || {
            let started = Instant::now();
            let read = fill_pending(drive, &handle, None, true, stop);
            eprintln!(
                "[SCOPE] {drive}:\\ background security id read: read={read} ms={}",
                started.elapsed().as_millis()
            );
            draining()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .remove(&drive);
        });
    if spawned.is_err() {
        draining()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&drive);
    }
}

fn store_read_ids(vol: &mut VolumeIndex, ids: impl IntoIterator<Item = (u64, u32)>) -> usize {
    let mut stored = 0;
    for (frn, id) in ids {
        if !vol.pending_security_ids.contains(&frn)
            && vol.records.get(&frn).is_some_and(|record| record.is_dir())
        {
            vol.dir_security_ids.insert(frn, id);
            stored += 1;
        }
    }
    stored
}

/// Read every queued id in one sequential pass over the MFT. Directories the
/// pass found no id for stay unread (they are checked live); directories
/// queued during the pass are left for the batch reader.
fn fill_sequential(drive: char, handle: &VolumeIndexHandle, stop: &impl Fn() -> bool) -> usize {
    let started = Instant::now();
    // Taken out of the queue first, so changes during the pass queue again.
    let queued: HashSet<u64> = std::mem::take(&mut handle.write().pending_security_ids);
    let scanned = crate::mft_reader::read_dir_security_ids_sequential(
        drive,
        |done, total| handle.write().security_ids_scan = Some((done, total)),
        stop,
    );
    let ids = match scanned {
        Ok(ids) => ids,
        Err(error) => {
            eprintln!(
                "[SCOPE] {drive}:\\ sequential security id read failed: {}",
                crate::redact_paths(&error)
            );
            let mut vol = handle.write();
            vol.security_ids_scan = None;
            vol.pending_security_ids.extend(queued);
            return 0;
        }
    };
    let mut vol = handle.write();
    vol.security_ids_scan = None;
    let read = store_read_ids(
        &mut vol,
        ids.into_iter().filter(|(frn, _)| queued.contains(frn)),
    );
    // Persist the result so the next start restores it.
    vol.binary_dirty = true;
    eprintln!(
        "[SCOPE] {drive}:\\ sequential security id read: queued={} read={read} ms={}",
        queued.len(),
        started.elapsed().as_millis()
    );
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
                let mut vol = handle.write();
                read += store_read_ids(&mut vol, ids);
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

    fn many_dirs(drive: char) -> VolumeIndexHandle {
        let mut index = VolumeIndex::empty(drive);
        assert!(index.insert_record(5, "", 5, true, false));
        for frn in 100..100 + SEQUENTIAL_MIN as u64 {
            assert!(index.insert_record(frn, &format!("d{frn}"), 5, true, false));
        }
        crate::volume_indices::handle_from(index)
    }

    #[test]
    fn background_fill_leaves_large_queues_to_the_sequential_pass() {
        let handle = many_dirs('#');
        assert_eq!(fill_pending('#', &handle, None, false, || false), 0);
        assert!(
            !handle.read().security_ids_seeded,
            "the blocking fill seeds"
        );
        handle.write().security_ids_seeded = true;
        seed(&mut handle.write());
        assert_eq!(fill_pending('#', &handle, None, false, || false), 0);
    }

    #[test]
    fn failed_sequential_pass_falls_back_and_clears_progress() {
        // Drive '#' cannot be opened: both the pass and the batches fail.
        let handle = many_dirs('#');
        assert_eq!(fill_pending('#', &handle, None, true, || false), 0);
        let vol = handle.read();
        assert!(!vol.security_ids_filling);
        assert_eq!(vol.security_ids_scan, None);
        assert_eq!(vol.pending_security_ids.len(), SEQUENTIAL_MIN + 1);
        assert_eq!(progress(&vol), None);
    }

    #[test]
    fn ids_of_requeued_or_deleted_directories_are_not_stored() {
        let mut index = VolumeIndex::empty('C');
        assert!(index.insert_record(5, "", 5, true, false));
        assert!(index.insert_record(10, "read", 5, true, false));
        assert!(index.insert_record(11, "changed", 5, true, false));
        assert!(index.insert_record(20, "file.txt", 5, false, false));
        // Security of 11 changed while it was being read.
        index.pending_security_ids.insert(11);

        let stored = store_read_ids(&mut index, [(10, 1), (11, 2), (12, 3), (20, 4)]);

        assert_eq!(stored, 1);
        assert_eq!(index.dir_security_ids, HashMap::from([(10, 1)]));
        assert!(index.pending_security_ids.contains(&11));
    }
}
