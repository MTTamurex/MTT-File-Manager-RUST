//! Brings a client scope up to date with the directories created, moved or
//! re-secured since it was built, re-deciding only their subtrees.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use super::{build, ClientToken, Entry, RestrictedDirs, ROOT_FRN};
use crate::file_index::{directory_chain, VolumeIndex};
use crate::volume_indices::VolumeIndexHandle;

/// A foreground request checks at most this many directories, including
/// the descendants of a moved or re-secured directory.
pub(super) const REQUEST_MAX_DIRS: usize = 64;
/// Past this many distinct changed subtrees a full rebuild is as cheap.
pub(super) const BACKGROUND_LIMIT: Limit = Limit::Roots(4_096);

pub(super) enum Limit {
    Request,
    Roots(usize),
}

fn exceeds_request_budget(vol: &VolumeIndex, roots: impl Iterator<Item = u64>) -> bool {
    if roots.size_hint().0 > REQUEST_MAX_DIRS {
        return true;
    }
    let mut remaining = REQUEST_MAX_DIRS as u64;
    for root in roots {
        // Each walk visits the root too. Leave unknown costs to the worker.
        let Some(descendants) = vol.cached_subfolder_count(root) else {
            return true;
        };
        if root == ROOT_FRN || descendants >= remaining {
            return true;
        }
        remaining -= 1 + descendants;
    }
    false
}

fn pending<'a>(
    vol: &'a VolumeIndex,
    entry: &'a Entry,
    retry_due: bool,
) -> Option<impl Iterator<Item = u64> + 'a> {
    let changes = vol.pending_scope_changes(entry.stamp.seq)?;
    let retry = retry_due
        .then_some(&entry.retry)
        .into_iter()
        .flatten()
        .copied();
    Some(changes.chain(retry))
}

/// Status can use an upper bound. Only a real update merges nested changes.
pub(super) fn needs_catch_up(vol: &VolumeIndex, entry: &Entry) -> bool {
    let retry_due = entry.retry_due();
    (retry_due || entry.stamp.seq != vol.scope_seq())
        && pending(vol, entry, retry_due).is_none_or(|changes| exceeds_request_budget(vol, changes))
}

fn parent_of(vol: &VolumeIndex, frn: u64) -> Option<u64> {
    VolumeIndex::primary_parent(frn, vol.records.get(&frn)?)
}

/// `frn` or one of its ancestors is in `set`.
fn within(vol: &VolumeIndex, frn: u64, set: &HashSet<u64>) -> bool {
    directory_chain(&vol.records, frn).any(|dir| set.contains(&dir))
}

enum Plan {
    Unchanged,
    /// Restricted directories to keep, and changed subtrees (FRN, path).
    Recheck(HashSet<u64>, Vec<(u64, String)>),
}

/// What to keep and what to re-decide: the restricted directories outside
/// every changed subtree, and the changed subtrees (top-most only, with
/// their paths) not already hidden. `None` when the work exceeds the
/// caller's limit or a full rebuild is needed.
fn plan(
    vol: &VolumeIndex,
    restricted: &HashSet<u64>,
    changes: impl IntoIterator<Item = u64>,
    limit: Limit,
) -> Option<Plan> {
    let mut changed = HashSet::new();
    for frn in changes {
        // The implicit volume root can be missing from the record store.
        if frn == ROOT_FRN {
            return None;
        }
        if vol.records.get(&frn).is_some_and(|record| record.is_dir()) {
            changed.insert(frn);
            // Even nested directories count. Avoid walking all their parent
            // chains on the pipe when the worker must do the update anyway.
            if matches!(limit, Limit::Request) && changed.len() > REQUEST_MAX_DIRS {
                return None;
            }
        }
    }
    if changed.is_empty() {
        return Some(Plan::Unchanged);
    }
    let tops: HashSet<u64> = changed
        .iter()
        .copied()
        .filter(|&frn| parent_of(vol, frn).is_none_or(|parent| !within(vol, parent, &changed)))
        .collect();
    let over_limit = match limit {
        Limit::Request => exceeds_request_budget(vol, tops.iter().copied()),
        Limit::Roots(max) => tops.len() > max,
    };
    if over_limit {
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
    Some(Plan::Recheck(kept, roots))
}

/// Apply the changes logged since `entry` was built, within `limit`.
pub(super) fn update(
    client: &ClientToken,
    handle: &VolumeIndexHandle,
    drive: char,
    entry: &mut Entry,
    limit: Limit,
) -> bool {
    let started = Instant::now();
    let retry_due = entry.retry_due();
    let (plan, seq) = {
        let vol = handle.read();
        if !entry.stamp.volume.matches(&vol) {
            return false;
        }
        let Some(changes) = pending(&vol, entry, retry_due) else {
            return false;
        };
        let Some(plan) = plan(&vol, &entry.restricted, changes, limit) else {
            return false;
        };
        (plan, vol.scope_seq())
    };
    let Plan::Recheck(mut restricted, roots) = plan else {
        // Short-lived directories can disappear before the next size request.
        // Keep the snapshot so a concurrent renewal can still publish.
        entry.stamp.seq = seq;
        if retry_due {
            entry.retry.clear();
        }
        return true;
    };
    let changed_roots = roots.len();
    // Carry forward only probes outside the trees being rechecked. A failed
    // retry stays hidden and is scheduled again without rescanning the volume.
    let mut retry = HashSet::new();
    if !retry_due {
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
    if retry_due || entry.retry.is_empty() {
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
        let Plan::Recheck(kept, roots) =
            plan(&index, &restricted, vec![11, 12, 14, 99], BACKGROUND_LIMIT).unwrap()
        else {
            panic!("a directory changed");
        };
        assert_eq!(kept, HashSet::from([13]));
        let roots: Vec<_> = roots.into_iter().map(|(frn, _)| frn).collect();
        assert_eq!(roots, vec![11]);
    }

    #[test]
    fn a_change_above_restricted_directories_drops_them_for_re_deciding() {
        let index = sample();
        let Plan::Recheck(kept, roots) =
            plan(&index, &HashSet::from([12, 14]), vec![10], BACKGROUND_LIMIT).unwrap()
        else {
            panic!("a directory changed");
        };
        assert_eq!(kept, HashSet::from([14]));
        assert_eq!(roots, vec![(10, r"C:\d10".to_string())]);
    }

    #[test]
    fn more_changed_subtrees_than_the_limit_are_not_planned() {
        let index = sample();
        assert!(plan(&index, &HashSet::new(), vec![10, 13], Limit::Roots(1)).is_none());
        assert!(plan(&index, &HashSet::new(), vec![10, 13], Limit::Roots(2)).is_some());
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
        let Plan::Recheck(_, roots) =
            plan(&index, &HashSet::new(), vec![parent], Limit::Request).unwrap()
        else {
            panic!("a directory changed");
        };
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
        assert!(plan(&index, &HashSet::new(), vec![12], Limit::Roots(1)).is_none());
        assert!(index.insert_record(10, "d10", 11, true, false));
        assert!(!crate::access_scope::covered_by_scope(
            &index,
            12,
            &HashSet::new()
        ));
        assert!(plan(&index, &HashSet::new(), vec![12], Limit::Roots(1)).is_none());
    }

    #[test]
    fn a_root_change_needs_a_full_rebuild() {
        assert!(plan(&sample(), &HashSet::new(), vec![ROOT], BACKGROUND_LIMIT).is_none());
        assert!(plan(
            &VolumeIndex::empty('C'),
            &HashSet::from([ROOT]),
            vec![ROOT],
            Limit::Request
        )
        .is_none());
    }
}
