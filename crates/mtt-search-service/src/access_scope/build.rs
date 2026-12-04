//! Decides which directories under a root a client cannot list.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, E_ACCESSDENIED};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};

use super::{descriptors, walk, ClientToken};
use crate::volume_indices::VolumeIndexHandle;

/// Whether the client may list directories with a given security id. A
/// descriptor never changes for an id, so answers are kept for the session.
pub(super) type Decisions = HashMap<u32, bool>;

/// Called with the client's token on the current thread.
pub(super) fn can_list_live(path: &str) -> bool {
    let wide: Vec<u16> = OsStr::new(&format!(r"\\?\{path}"))
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    match unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    } {
        Ok(handle) => {
            unsafe {
                let _ = CloseHandle(handle);
            }
            true
        }
        // Stale or unusual paths are not evidence of a restriction.
        Err(error) => error.code() != E_ACCESSDENIED,
    }
}

/// Collect the directories under `root_frn` (at `root_path`) and decide
/// which ones the client cannot list. Answers per security id are read from
/// and added to `decisions`.
pub(super) fn walk_as(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    drive: char,
    root_frn: u64,
    root_path: &str,
    decisions: &mut Decisions,
) -> HashSet<u64> {
    // Ids still missing (first request after start) are read now.
    super::fill_security_ids(drive, handle, None, true, || false);
    let (dirs, ids, volume_serial, mut paths) = {
        let vol = handle.read();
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
                        && !descriptors::is_cached(vol.volume_serial, *id)
                }
            };
            if needs_path {
                paths.insert(i, walk::path_of(&vol, &dirs, root_path, i));
            }
        }
        (dirs, ids, vol.volume_serial, paths)
    };

    let mut first_of_id: HashMap<u32, usize> = HashMap::new();
    for (i, id) in ids.iter().enumerate() {
        if let Some(id) = id {
            first_of_id.entry(*id).or_insert(i);
        }
    }
    let mut undecided = HashSet::new();
    for (&id, &i) in &first_of_id {
        if decisions.contains_key(&id) {
            continue;
        }
        let answer = descriptors::descriptor(volume_serial, id, paths.get(&i).map(String::as_str))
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
    if !undecided.is_empty() {
        // Unreadable descriptors: those directories are opened live.
        let vol = handle.read();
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
    let restricted = walk::build_restricted(
        &dirs,
        |i| match ids[i].and_then(|id| decisions.get(&id).copied()) {
            Some(allowed) => allowed,
            None => {
                live_checks.fetch_add(1, Ordering::Relaxed);
                paths.get(&i).is_some_and(|path| can_list_live(path))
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
    restricted
}
