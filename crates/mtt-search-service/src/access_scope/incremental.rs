//! Brings a client scope up to date with the directories created, moved or
//! re-secured since it was built, re-deciding only their subtrees.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use super::{build, ClientToken, Entry, RestrictedDirs, ROOT_FRN};
use crate::file_index::{directory_chain, VolumeIndex};
use crate::volume_indices::VolumeIndexHandle;

/// Past this many changed subtrees a full rebuild is as cheap.
pub(super) const MAX_CHANGED_ROOTS: usize = 4_096;

fn parent_of(vol: &VolumeIndex, frn: u64) -> Option<u64> {
    VolumeIndex::primary_parent(frn, vol.records.get(&frn)?)
}

/// `frn` or one of its ancestors is in `set`.
fn within(vol: &VolumeIndex, frn: u64, set: &HashSet<u64>) -> bool {
    directory_chain(&vol.records, frn).any(|dir| set.contains(&dir))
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
        // The implicit volume root can be missing from the record store.
        .filter(|frn| {
            *frn == ROOT_FRN || vol.records.get(frn).is_some_and(|record| record.is_dir())
        })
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
        entry
            .stamp
            .volume
            .matches(&vol)
            .then(|| vol.scope_changes_since(entry.stamp.seq))
            .flatten()
            .and_then(|mut changes| {
                if started >= entry.retry_at {
                    changes.extend(entry.retry.iter().copied());
                }
                plan(&vol, &entry.restricted, changes, max_changed_roots)
                    .map(|plan| (plan, vol.scope_seq()))
            })
    };
    let Some(((mut restricted, roots), seq)) = planned else {
        return false;
    };
    let changed_roots = roots.len();
    // Carry forward only probes outside the trees being rechecked. A failed
    // retry stays hidden and is scheduled again without rescanning the volume.
    let mut retry = HashSet::new();
    if started < entry.retry_at {
        retry.extend(entry.retry.intersection(&restricted).copied());
    }
    for (frn, path) in roots {
        let Ok(result) = build::walk_as(
            client,
            handle,
            &entry.stamp.volume,
            frn,
            &path,
            &mut entry.decisions,
        ) else {
            return false;
        };
        restricted.extend(result.restricted);
        retry.extend(result.retry);
    }
    if started >= entry.retry_at || entry.retry.is_empty() {
        entry.retry_at = Instant::now() + super::LIVE_RETRY_DELAY;
    }
    entry.retry = retry;
    entry.restricted = RestrictedDirs::new(restricted);
    entry.stamp.seq = seq;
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
    fn deep_scope_updates_never_check_a_truncated_path() {
        let mut index = sample();
        let mut parent = 12;
        let mut expected = String::from(r"C:\d10\d11\d12");
        for frn in 100..400 {
            assert!(index.insert_record(frn, "d", parent, true, false));
            expected.push_str(r"\d");
            parent = frn;
        }
        let (_, roots) = plan(&index, &HashSet::new(), vec![parent], 1).unwrap();
        assert_eq!(roots, [(parent, expected)]);
        assert!(within(&index, parent, &HashSet::from([10])));
        assert!(!crate::access_scope::covered_by_scope(
            &index,
            parent,
            &HashSet::from([10])
        ));
        assert!(crate::access_scope::covered_by_scope(
            &index,
            parent,
            &HashSet::new()
        ));
    }

    #[test]
    fn incomplete_or_cyclic_parent_chains_cannot_authorize_a_subtree() {
        let mut index = sample();
        index.remove_record(10);
        assert!(!crate::access_scope::covered_by_scope(
            &index,
            12,
            &HashSet::new()
        ));
        assert!(plan(&index, &HashSet::new(), vec![12], 1).is_none());
        assert!(index.insert_record(10, "d10", 11, true, false));
        assert!(!crate::access_scope::covered_by_scope(
            &index,
            12,
            &HashSet::new()
        ));
        assert!(plan(&index, &HashSet::new(), vec![12], 1).is_none());
    }

    #[test]
    fn a_root_change_needs_a_full_rebuild() {
        assert!(plan(&sample(), &HashSet::new(), vec![ROOT], MAX_CHANGED_ROOTS).is_none());
        assert!(plan(
            &VolumeIndex::empty('C'),
            &HashSet::from([ROOT]),
            vec![ROOT],
            1
        )
        .is_none());
    }
}
