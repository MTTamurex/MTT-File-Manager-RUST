//! Finds the directories a client cannot list.
//!
//! Directories are checked one depth level at a time. A directory below a
//! denied one is never checked: its whole subtree is already hidden.

use std::collections::HashSet;

use crate::file_index::VolumeIndex;

const MAX_WORKERS: usize = 8;
/// Smaller levels are not worth spawning threads for.
const MIN_PARALLEL_LEVEL: usize = 256;

pub(crate) struct ScopeDir {
    pub(crate) frn: u64,
    /// Index of the parent in the same list; `None` for the walk root.
    pub(crate) parent: Option<usize>,
    pub(crate) depth: u16,
}

/// Every directory under `root_frn` (inclusive), parents before children.
/// Paths are built only for the few directories that need one ([`path_of`]).
pub(crate) fn collect_dirs(vol: &VolumeIndex, root_frn: u64) -> Vec<ScopeDir> {
    let mut dirs = vec![ScopeDir {
        frn: root_frn,
        parent: None,
        depth: 0,
    }];
    let mut seen = HashSet::from([root_frn]);
    let mut next = 0usize;
    while next < dirs.len() {
        let (frn, depth) = (dirs[next].frn, dirs[next].depth);
        for (child, record) in vol.primary_children(frn) {
            if !record.is_dir() || !seen.insert(child) {
                continue;
            }
            dirs.push(ScopeDir {
                frn: child,
                parent: Some(next),
                depth: depth.saturating_add(1),
            });
        }
        next += 1;
    }
    dirs
}

/// Full path of `dirs[i]`, where `dirs[0]` is at `root_path`.
pub(crate) fn path_of(vol: &VolumeIndex, dirs: &[ScopeDir], root_path: &str, i: usize) -> String {
    path_from_names(dirs, root_path, i, |index| {
        vol.records
            .get(&dirs[index].frn)
            .and_then(|record| vol.names.try_get(record.name_ref()))
            .unwrap_or_default()
    })
}

pub(super) fn path_from_names<'a>(
    dirs: &[ScopeDir],
    root_path: &str,
    i: usize,
    name: impl Fn(usize) -> &'a str,
) -> String {
    let mut names = Vec::new();
    let mut current = i;
    while let Some(parent) = dirs[current].parent {
        names.push(name(current));
        current = parent;
    }
    let mut path = root_path.to_string();
    for name in names.iter().rev() {
        if !path.ends_with('\\') {
            path.push('\\');
        }
        path.push_str(name);
    }
    path
}

fn check_level<C, R>(level: &[usize], can_list: &C, run_worker: &R) -> Vec<usize>
where
    C: Fn(usize) -> bool + Sync,
    R: Fn(&mut dyn FnMut()) -> bool + Sync,
{
    let check_chunk = |chunk: &[usize]| {
        let mut denied = Vec::new();
        let ran = run_worker(&mut || {
            denied.extend(chunk.iter().copied().filter(|&i| !can_list(i)));
        });
        // Fail closed: unchecked directories are not assumed visible.
        if ran {
            denied
        } else {
            chunk.to_vec()
        }
    };
    if level.len() < MIN_PARALLEL_LEVEL {
        return check_chunk(level);
    }
    let chunk_len = level.len().div_ceil(MAX_WORKERS);
    std::thread::scope(|scope| {
        let workers: Vec<_> = level
            .chunks(chunk_len)
            .map(|chunk| scope.spawn(move || check_chunk(chunk)))
            .collect();
        workers
            .into_iter()
            .zip(level.chunks(chunk_len))
            .flat_map(|(worker, chunk)| worker.join().unwrap_or_else(|_| chunk.to_vec()))
            .collect()
    })
}

/// FRNs of the top-most directories the client cannot list.
///
/// `can_list(i)` decides `dirs[i]`. `run_worker` runs a closure in the
/// client's security context on the calling thread and returns false if it
/// could not; `can_list` is called only inside it.
pub(crate) fn build_restricted<C, R>(dirs: &[ScopeDir], can_list: C, run_worker: R) -> HashSet<u64>
where
    C: Fn(usize) -> bool + Sync,
    R: Fn(&mut dyn FnMut()) -> bool + Sync,
{
    // hidden[i]: i or an ancestor is denied.
    let mut hidden = vec![false; dirs.len()];
    let mut restricted = HashSet::new();
    let mut start = 0usize;
    while start < dirs.len() {
        let depth = dirs[start].depth;
        let end = start
            + dirs[start..]
                .iter()
                .take_while(|dir| dir.depth == depth)
                .count();
        let level: Vec<usize> = (start..end)
            .filter(|&i| !dirs[i].parent.is_some_and(|parent| hidden[parent]))
            .collect();
        for i in start..end {
            if let Some(parent) = dirs[i].parent {
                hidden[i] = hidden[parent];
            }
        }
        for i in check_level(&level, &can_list, &run_worker) {
            hidden[i] = true;
            restricted.insert(dirs[i].frn);
        }
        start = end;
    }
    restricted
}

#[cfg(test)]
#[path = "walk_tests.rs"]
mod tests;
