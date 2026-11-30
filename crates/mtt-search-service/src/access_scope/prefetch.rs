//! Reads everything a client's scope needs that does not depend on the
//! client, as soon as a volume is ready: missing security ids and one
//! security descriptor per id. A client then only runs the access checks.

use std::collections::HashSet;
use std::time::Instant;

use super::{descriptors, walk, ROOT_FRN};
use crate::volume_indices::VolumeIndexHandle;

/// Runs as LocalSystem, not impersonating. Stops early when `stop` is set.
pub(crate) fn prefetch(drive: char, handle: &VolumeIndexHandle, stop: impl Fn() -> bool) {
    let started = Instant::now();
    let ids_read = super::fill_security_ids(drive, handle, None, true, &stop);
    if stop() {
        return;
    }
    let (dirs, ids, volume_serial) = {
        let vol = handle.read();
        let dirs = walk::collect_dirs(&vol, ROOT_FRN, &format!("{drive}:\\"));
        let ids: Vec<Option<u32>> = dirs
            .iter()
            .map(|dir| vol.dir_security_ids.get(&dir.frn).copied())
            .collect();
        (dirs, ids, vol.volume_serial)
    };
    let mut seen = HashSet::new();
    for (dir, id) in dirs.iter().zip(&ids) {
        let Some(id) = *id else { continue };
        if !seen.insert(id) {
            continue;
        }
        if stop() {
            return;
        }
        descriptors::descriptor(volume_serial, id, &dir.path);
    }
    eprintln!(
        "[SCOPE] {drive}:\\ prefetched security ids_read={ids_read} descriptors={} ms={}",
        seen.len(),
        started.elapsed().as_millis()
    );
}
