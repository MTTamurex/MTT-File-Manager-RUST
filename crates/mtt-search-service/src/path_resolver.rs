use std::collections::HashMap;

use crate::file_index::{directory_chain, VolumeIndex};

/// The NTFS root directory's File Reference Number.
const NTFS_ROOT_FRN: u64 = 5;

/// Bound the number of intermediate strings retained per lookup, without
/// cutting off any components of the path used for permission checks.
const MAX_CACHED_PREFIXES: usize = 256;

/// Reconstruct full path with directory path caching.
///
/// The `dir_cache` maps directory FRN → full directory path string.
/// This avoids redundant parent-chain walks when many files share parent
/// directories, which is the common case during search result resolution.
pub fn resolve_path_cached(
    frn: u64,
    index: &VolumeIndex,
    dir_cache: &mut HashMap<u64, String>,
) -> Option<String> {
    let record = index.records.get(&frn)?;
    let file_name = index.names.get(record.name_ref());

    if frn == NTFS_ROOT_FRN {
        return None;
    }

    let parent_frn = record.parent_ref;

    // Self-referencing or zero parent: treat as top-level item
    if parent_frn == frn || parent_frn == 0 {
        return Some(format!("{}:\\{}", index.drive_letter, file_name));
    }

    // Parent is root: direct child of volume root
    if parent_frn == NTFS_ROOT_FRN {
        return Some(format!("{}:\\{}", index.drive_letter, file_name));
    }

    // Fast path: parent directory path is already cached
    if let Some(parent_path) = dir_cache.get(&parent_frn) {
        return Some(format!("{}\\{}", parent_path, file_name));
    }

    // Slow path: walk parent chain and cache intermediate directory paths
    let parent_path = resolve_dir_path(parent_frn, index, dir_cache)?;

    Some(format!("{}\\{}", parent_path, file_name))
}

/// Path of the directory that holds a record whose parent is `parent_frn`,
/// spelled like the parent of a [`resolve_path_cached`] result (`C:\` for
/// the volume root, `C:\Dir` otherwise).
pub fn resolve_parent_dir_cached(
    parent_frn: u64,
    index: &VolumeIndex,
    dir_cache: &mut HashMap<u64, String>,
) -> Option<String> {
    if parent_frn == NTFS_ROOT_FRN || parent_frn == 0 {
        return Some(format!("{}:\\", index.drive_letter));
    }
    resolve_dir_path(parent_frn, index, dir_cache)
}

/// Resolve the full path of a directory by walking its parent chain.
/// Caches intermediate directory paths for future lookups.
fn resolve_dir_path(
    dir_frn: u64,
    index: &VolumeIndex,
    cache: &mut HashMap<u64, String>,
) -> Option<String> {
    let mut chain = Vec::new();
    let mut prefix = None;
    for current in directory_chain(&index.records, dir_frn) {
        if current == NTFS_ROOT_FRN || current == 0 {
            prefix = Some(format!("{}:", index.drive_letter));
            break;
        }
        if let Some(cached) = cache.get(&current) {
            prefix = Some(cached.clone());
            break;
        }
        let rec = index.records.get(&current)?;
        chain.push((current, index.names.try_get(rec.name_ref())?));
    }

    // A broken or cyclic chain has no trusted prefix.
    let mut path = prefix?;
    for (i, (frn, name)) in chain.into_iter().rev().enumerate() {
        path.push('\\');
        path.push_str(name);
        if i < MAX_CACHED_PREFIXES || frn == dir_frn {
            cache.insert(frn, path.clone());
        }
    }

    Some(path)
}
