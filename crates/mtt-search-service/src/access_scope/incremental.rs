//! Brings a client scope up to date with the directories created, moved or
//! re-secured since it was built, re-deciding only their subtrees.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use super::{build, ClientToken, Entry, MAX_ANCESTOR_DEPTH, ROOT_FRN};
use crate::file_index::VolumeIndex;
use crate::volume_indices::VolumeIndexHandle;

/// Past this many changed subtrees a full rebuild is as cheap.
pub(super) const MAX_CHANGED_ROOTS: usize = 4_096;

fn parent_of(vol: &VolumeIndex, frn: u64) -> Option<u64> {
    let parent = vol.records.get(&frn)?.parent_ref;
    (parent != frn && parent != 0).then_some(parent)
}

/// `frn` or one of its ancestors is in `set`.
fn within(vol: &VolumeIndex, frn: u64, set: &HashSet<u64>) -> bool {
    let mut current = Some(frn);
    for _ in 0..MAX_ANCESTOR_DEPTH {
        let Some(dir) = current else {
            return false;
        };
        if set.contains(&dir) {
            return true;
        }
        current = parent_of(vol, dir);
    }
    false
}

/// Restricted directories to keep, and changed subtrees (FRN, path) to
/// re-decide.
type Plan = (HashSet<u64>, Vec<(u64, String)>);

/// What to keep and what to re-decide: the restricted directories outside
/// every changed subtree, and the changed subtrees (top-most only, with
/// their paths) not already hidden. `None` when more than `max_roots`
/// subtrees changed or a full rebuild is needed.
fn plan(
    vol: &VolumeIndex,
    restricted: &HashSet<u64>,
    changes: Vec<u64>,
    max_roots: usize,
) -> Option<Plan> {
    let changed: HashSet<u64> = changes
        .into_iter()
        .filter(|frn| vol.records.get(frn).is_some_and(|record| record.is_dir()))
        .collect();
    if changed.contains(&ROOT_FRN) {
        return None;
    }
    let tops: HashSet<u64> = changed
        .iter()
        .copied()
        .filter(|&frn| parent_of(vol, frn).is_none_or(|parent| !within(vol, parent, &changed)))
        .collect();
    if tops.len() > max_roots {
        return None;
    }
    let kept: HashSet<u64> = restricted
        .iter()
        .copied()
        .filter(|&dir| !within(vol, dir, &tops))
        .collect();
    let mut path_cache = HashMap::new();
    let mut roots = Vec::new();
    for top in tops {
        if parent_of(vol, top).is_some_and(|parent| within(vol, parent, &kept)) {
            continue; // Still hidden by a restricted ancestor.
        }
        let path = crate::path_resolver::resolve_path_cached(top, vol, &mut path_cache)?;
        roots.push((top, path));
    }
    Some((kept, roots))
}

/// Apply the changes logged since `entry` was built. Returns `false`, with
/// `entry` unchanged, when they are no longer known or more than
/// `max_changed_roots` subtrees changed.
pub(super) fn update(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    drive: char,
    entry: &mut Entry,
    max_changed_roots: usize,
) -> bool {
    let started = Instant::now();
    let planned = {
        let vol = handle.read();
        (vol.scope_log_id() == entry.log_id)
            .then(|| vol.scope_changes_since(entry.seq))
            .flatten()
            .and_then(|changes| {
                plan(&vol, &entry.restricted, changes, max_changed_roots)
                    .map(|plan| (plan, vol.scope_seq()))
            })
    };
    let Some(((mut restricted, roots), seq)) = planned else {
        return false;
    };
    let changed_roots = roots.len();
    for (frn, path) in roots {
        restricted.extend(build::walk_as(
            client,
            handle,
            drive,
            frn,
            &path,
            &mut entry.decisions,
        ));
    }
    entry.restricted = Arc::new(restricted);
    entry.seq = seq;
    eprintln!(
        "[SCOPE] {drive}:\\ access scope updated changed_roots={changed_roots} ms={}",
        started.elapsed().as_millis()
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: u64 = 5;

    /// root ── a(10) ── b(11) ── c(12)
    ///      └─ d(13) ── e(14)
    fn sample() -> VolumeIndex {
        let mut index = VolumeIndex::empty('C');
        assert!(index.insert_record(ROOT, "", ROOT, true, false));
        for (frn, parent) in [(10, ROOT), (11, 10), (12, 11), (13, ROOT), (14, 13)] {
            assert!(index.insert_record(frn, &format!("d{frn}"), parent, true, false));
        }
        index
    }

    #[test]
    fn changed_subtrees_are_redecided_top_most_and_unless_hidden() {
        let index = sample();
        let restricted = HashSet::from([11, 13]);
        // 12 is inside 11 (hidden) whose own change re-decides it; 14 is
        // hidden by 13, which did not change.
        let (kept, roots) =
            plan(&index, &restricted, vec![11, 12, 14, 99], MAX_CHANGED_ROOTS).unwrap();
        assert_eq!(kept, HashSet::from([13]));
        let roots: Vec<_> = roots.into_iter().map(|(frn, _)| frn).collect();
        assert_eq!(roots, vec![11]);
    }

    #[test]
    fn a_change_above_restricted_directories_drops_them_for_re_deciding() {
        let index = sample();
        let (kept, roots) = plan(
            &index,
            &HashSet::from([12, 14]),
            vec![10],
            MAX_CHANGED_ROOTS,
        )
        .unwrap();
        assert_eq!(kept, HashSet::from([14]));
        assert_eq!(roots, vec![(10, r"C:\d10".to_string())]);
    }

    #[test]
    fn more_changed_subtrees_than_the_limit_are_not_planned() {
        let index = sample();
        assert!(plan(&index, &HashSet::new(), vec![10, 13], 1).is_none());
        assert!(plan(&index, &HashSet::new(), vec![10, 13], 2).is_some());
    }

    #[test]
    fn a_root_change_needs_a_full_rebuild() {
        assert!(plan(&sample(), &HashSet::new(), vec![ROOT], MAX_CHANGED_ROOTS).is_none());
    }
}
