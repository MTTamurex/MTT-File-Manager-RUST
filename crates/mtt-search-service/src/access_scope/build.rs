//! Decides which directories under a root a client cannot list.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{descriptors, walk, ClientToken, IndexedVolume};
use crate::volume_indices::VolumeIndexHandle;

/// Whether the client may list directories with a given security id. A
/// descriptor never changes for an id, so answers are kept for the session.
pub(super) type Decisions = HashMap<u32, bool>;

pub(super) struct WalkResult {
    pub restricted: HashSet<u64>,
    pub retry: HashSet<u64>,
}

/// Collect the directories under `root_frn` (at `root_path`) and decide
/// which ones the client cannot list. Answers per security id are read from
/// and added to `decisions`. A directory whose security id is not read yet
/// is decided by opening it as the client; ids are never read here.
pub(super) fn walk_as(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    volume: &IndexedVolume,
    root_frn: u64,
    root_path: &str,
    decisions: &mut Decisions,
) -> Result<WalkResult, &'static str> {
    let drive = volume.drive;
    let (dirs, ids, cache, mut paths) = {
        let vol = handle.read();
        if !volume.matches(&vol) {
            return Err("Live path validation failed");
        }
        let dirs = walk::collect_dirs(&vol, root_frn);
        let ids: Vec<Option<u32>> = dirs
            .iter()
            .map(|dir| vol.dir_security_ids.get(&dir.frn).copied())
            .collect();
        // Paths only where needed: directories opened live (no id), and one
        // directory per id whose descriptor must still be read.
        let mut paths = HashMap::new();
        let mut seen = HashSet::new();
        for (i, id) in ids.iter().enumerate() {
            let needs_path = match id {
                None => true,
                Some(id) => {
                    !decisions.contains_key(id)
                        && seen.insert(*id)
                        && !vol.descriptors().is_cached(*id)
                }
            };
            if needs_path {
                paths.insert(i, walk::path_of(&vol, &dirs, root_path, i));
            }
        }
        (dirs, ids, vol.descriptors().clone(), paths)
    };

    let mut first_of_id: HashMap<u32, usize> = HashMap::new();
    for (i, id) in ids.iter().enumerate() {
        if let Some(id) = id {
            first_of_id.entry(*id).or_insert(i);
        }
    }
    let mut undecided = HashSet::new();
    let read_id = super::security_ids::verifier(volume);
    for (&id, &i) in &first_of_id {
        if decisions.contains_key(&id) {
            continue;
        }
        let answer = cache
            .descriptor(
                volume,
                id,
                dirs[i].frn,
                paths.get(&i).map(String::as_str),
                &read_id,
            )
            .and_then(|descriptor| descriptors::can_list(&descriptor, client.handle()));
        match answer {
            Some(allowed) => {
                decisions.insert(id, allowed);
            }
            None => {
                undecided.insert(id);
            }
        }
    }
    drop(read_id);
    if !undecided.is_empty() {
        // Unreadable descriptors: those directories are opened live.
        let vol = handle.read();
        if !volume.matches(&vol) {
            return Err("Live path validation failed");
        }
        for (i, id) in ids.iter().enumerate() {
            if id.is_some_and(|id| undecided.contains(&id)) {
                paths
                    .entry(i)
                    .or_insert_with(|| walk::path_of(&vol, &dirs, root_path, i));
            }
        }
    }

    let decisions = &*decisions;
    let live_checks = AtomicUsize::new(0);
    let retry = parking_lot::Mutex::new(HashSet::new());
    let restricted = walk::build_restricted(
        &dirs,
        |i| match ids[i].and_then(|id| decisions.get(&id).copied()) {
            Some(allowed) => allowed,
            None => {
                live_checks.fetch_add(1, Ordering::Relaxed);
                let frn = dirs[i].frn;
                paths
                    .get(&i)
                    .and_then(|path| volume.can_list(path, frn))
                    .unwrap_or_else(|| {
                        retry.lock().insert(frn);
                        false
                    })
            }
        },
        |work| match client.run_as(work) {
            Ok(()) => true,
            Err(error) => {
                eprintln!("[SCOPE] {error}");
                false
            }
        },
    );
    eprintln!(
        "[SCOPE] {drive}:\\ access scope dirs={} security_ids={} live_checks={} restricted={}",
        dirs.len(),
        first_of_id.len(),
        live_checks.into_inner(),
        restricted.len()
    );
    Ok(WalkResult {
        restricted,
        retry: retry.into_inner(),
    })
}
