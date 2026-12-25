//! Reads everything a client's scope needs that does not depend on the
//! client, as soon as a volume is ready: missing security ids and one
//! security descriptor per id. A client then only runs the access checks.

use std::collections::HashSet;
use std::time::Instant;

use super::{walk, IndexedVolume, ROOT_FRN};
use crate::volume_indices::VolumeIndexHandle;

/// Runs as LocalSystem, not impersonating. Stops early when `stop` is set.
pub(crate) fn prefetch(drive: char, handle: &VolumeIndexHandle, stop: impl Fn() -> bool) {
    let started = Instant::now();
    let ids_read = super::fill_security_ids(drive, handle, None, true, &stop);
    if stop() {
        return;
    }
    // One directory per security id whose descriptor is not read yet.
    let (to_read, volume, cache) = {
        let vol = handle.read();
        let dirs = walk::collect_dirs(&vol, ROOT_FRN);
        let root_path = format!("{drive}:\\");
        let mut seen = HashSet::new();
        let to_read: Vec<_> = dirs
            .iter()
            .enumerate()
            .filter_map(|(i, dir)| {
                let id = *vol.dir_security_ids.get(&dir.frn)?;
                (seen.insert(id) && !vol.descriptors().is_cached(id))
                    .then(|| (id, dir.frn, walk::path_of(&vol, &dirs, &root_path, i)))
            })
            .collect();
        (to_read, IndexedVolume::of(&vol), vol.descriptors().clone())
    };
    let read_id = super::security_ids::verifier(&volume);
    for (id, frn, path) in &to_read {
        if stop() {
            return;
        }
        cache.descriptor(&volume, *id, *frn, Some(path), &read_id);
    }
    eprintln!(
        "[SCOPE] {drive}:\\ prefetched security ids_read={ids_read} descriptors={} ms={}",
        to_read.len(),
        started.elapsed().as_millis()
    );
}
