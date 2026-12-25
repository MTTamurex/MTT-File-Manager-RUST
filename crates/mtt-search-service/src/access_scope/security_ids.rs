//! Directory security ids, read from the MFT as LocalSystem.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

mod reader;

use super::IndexedVolume;
use crate::file_index::VolumeIndex;
use crate::volume_indices::VolumeIndexHandle;
pub(super) use reader::verifier;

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

fn take_batch(handle: &VolumeIndexHandle, volume: &IndexedVolume, block: bool) -> Vec<u64> {
    let mut vol = if block {
        handle.write()
    } else {
        match handle.try_write() {
            Some(vol) => vol,
            None => return Vec::new(),
        }
    };
    if !volume.matches(&vol) {
        return Vec::new();
    }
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
    let lock = fill_lock(drive);
    if !block {
        // Do not consume requeued IDs while an earlier read is in flight.
        let Ok(_guard) = lock.try_lock() else {
            return 0;
        };
        let vol = handle.read();
        if vol.security_ids_filling
            || !vol.security_ids_seeded
            || vol.pending_security_ids.len() >= SEQUENTIAL_MIN
        {
            return 0;
        }
        let volume = IndexedVolume::of(&vol);
        drop(vol);
        return fill_batches(&volume, handle, budget, false, stop);
    }

    let _fill = lock.lock().unwrap_or_else(|poison| poison.into_inner());
    let (volume, queued) = {
        let mut vol = handle.write();
        seed(&mut vol);
        vol.security_ids_queued = vol.pending_security_ids.len();
        vol.security_ids_filling = vol.security_ids_queued > 0;
        (IndexedVolume::of(&vol), vol.security_ids_queued)
    };
    let mut read = 0;
    if queued >= SEQUENTIAL_MIN {
        read += fill_sequential(&volume, handle, &stop);
    }
    read += fill_batches(&volume, handle, budget, true, &stop);
    let mut vol = handle.write();
    if !volume.matches(&vol) {
        return 0;
    }
    vol.security_ids_filling = false;
    vol.security_ids_queued = 0;
    vol.security_ids_scan = None;
    read
}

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

/// Never publish an old read after a directory is requeued or removed.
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
fn fill_sequential(
    volume: &IndexedVolume,
    handle: &VolumeIndexHandle,
    stop: &impl Fn() -> bool,
) -> usize {
    let drive = volume.drive;
    let started = Instant::now();
    // Taken out of the queue first, so changes during the pass queue again.
    let queued = {
        let mut vol = handle.write();
        if !volume.matches(&vol) {
            return 0;
        }
        std::mem::take(&mut vol.pending_security_ids)
    };
    let scanned = super::Device::open(volume).and_then(|device| {
        crate::mft_reader::read_dir_security_ids_sequential(
            device.handle(),
            |done, total| {
                let mut vol = handle.write();
                if volume.matches(&vol) {
                    vol.security_ids_scan = Some((done, total));
                }
            },
            stop,
        )
    });
    let mut vol = handle.write();
    if !volume.matches(&vol) {
        return 0;
    }
    vol.security_ids_scan = None;
    let ids = match scanned {
        Ok(ids) => ids,
        Err(error) => {
            eprintln!(
                "[SCOPE] {drive}:\\ sequential security id read failed: {}",
                crate::redact_paths(&error)
            );
            vol.pending_security_ids.extend(queued);
            return 0;
        }
    };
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
    volume: &IndexedVolume,
    handle: &VolumeIndexHandle,
    budget: Option<Duration>,
    block: bool,
    stop: impl Fn() -> bool,
) -> usize {
    let drive = volume.drive;
    let started = Instant::now();
    let mut read = 0usize;
    while !stop() && budget.is_none_or(|budget| started.elapsed() < budget) {
        let batch = take_batch(handle, volume, block);
        if batch.is_empty() {
            break;
        }
        let result = reader::read_ids(volume, &batch);
        let mut vol = handle.write();
        if !volume.matches(&vol) {
            break;
        }
        match result {
            Ok(ids) => {
                read += store_read_ids(&mut vol, ids);
                // Persist a completed fill so the next start restores it.
                if vol.pending_security_ids.is_empty() {
                    vol.binary_dirty = true;
                }
            }
            Err(error) => {
                vol.pending_security_ids.extend(batch);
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
mod tests;
