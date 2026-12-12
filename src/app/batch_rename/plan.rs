//! Execution order for a batch whose destinations can be other items' sources.

use crate::infrastructure::windows::shell_operations::batch_rename_path_lengths_supported;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlannedRename {
    /// Rename the item from its source to its final name.
    Direct(usize),
    /// Move the item to a temporary name so a cycle of swaps can proceed.
    Park(usize),
    /// Move a parked item from its temporary name to its final name.
    Unpark(usize),
}

/// A unique name for a parked item. Every name has the same length, so
/// [`can_park`] can check any one of them.
pub(crate) fn temporary_name() -> String {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.subsec_nanos());
    format!(
        "~ren{:08x}{:04x}.tmp",
        nanos ^ std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed) & 0xffff
    )
}

/// Whether `source` can move to a temporary name in its folder. A temporary
/// name can be longer than the item's own, so a folder near the Windows path
/// limit may fit the final names but not the temporary one.
pub(crate) fn can_park(source: &Path) -> bool {
    batch_rename_path_lengths_supported(source, &source.with_file_name(temporary_name()))
}

/// The index of another item whose current source is exactly `index`'s
/// destination. That item must move out first.
pub(super) fn blockers(renames: &[(PathBuf, String)]) -> Vec<Option<usize>> {
    let by_source: HashMap<&Path, usize> = renames
        .iter()
        .enumerate()
        .map(|(index, (source, _))| (source.as_path(), index))
        .collect();
    renames
        .iter()
        .enumerate()
        .map(|(index, (source, name))| {
            by_source
                .get(source.with_file_name(name).as_path())
                .copied()
                .filter(|&other| other != index)
        })
        .collect()
}

/// Orders the batch so each item moves only after the item occupying its
/// destination has moved out. A cycle parks one member under a temporary name.
pub(crate) fn order_batch_renames(renames: &[(PathBuf, String)]) -> Vec<PlannedRename> {
    let count = renames.len();
    let blockers = blockers(renames);
    let mut waiters = vec![Vec::new(); count];
    for (index, blocker) in blockers.iter().enumerate() {
        if let Some(blocker) = *blocker {
            waiters[blocker].push(index);
        }
    }

    let mut plan = Vec::with_capacity(count);
    let mut done = vec![false; count];
    let mut freed = vec![false; count];
    let mut parked = vec![false; count];
    let mut ready: VecDeque<usize> = (0..count).filter(|&i| blockers[i].is_none()).collect();
    loop {
        while let Some(index) = ready.pop_front() {
            if done[index] {
                continue;
            }
            done[index] = true;
            plan.push(if parked[index] {
                PlannedRename::Unpark(index)
            } else {
                PlannedRename::Direct(index)
            });
            if !std::mem::replace(&mut freed[index], true) {
                ready.extend(waiters[index].iter().copied());
            }
        }

        // Everything left waits, directly or indirectly, on a cycle.
        let Some(mut member) = (0..count).find(|&i| !done[i] && !parked[i]) else {
            break;
        };
        for _ in 0..count {
            match blockers[member] {
                Some(next) => member = next,
                None => break,
            }
        }
        plan.push(PlannedRename::Park(member));
        parked[member] = true;
        freed[member] = true;
        ready.extend(waiters[member].iter().copied());
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::PlannedRename::{Direct, Park, Unpark};
    use super::*;

    fn batch(items: &[(&str, &str)]) -> Vec<(PathBuf, String)> {
        items
            .iter()
            .map(|(source, name)| (Path::new(r"C:\folder").join(source), (*name).to_owned()))
            .collect()
    }

    #[test]
    fn independent_items_keep_their_order() {
        let plan = order_batch_renames(&batch(&[("a.txt", "x.txt"), ("b.txt", "y.txt")]));
        assert_eq!(plan, [Direct(0), Direct(1)]);
    }

    #[test]
    fn a_chain_moves_the_occupant_first() {
        let plan = order_batch_renames(&batch(&[
            ("a.txt", "b.txt"),
            ("b.txt", "c.txt"),
            ("c.txt", "d.txt"),
        ]));
        assert_eq!(plan, [Direct(2), Direct(1), Direct(0)]);
    }

    #[test]
    fn a_swap_parks_one_member() {
        let plan = order_batch_renames(&batch(&[("a.txt", "b.txt"), ("b.txt", "a.txt")]));
        assert_eq!(plan, [Park(0), Direct(1), Unpark(0)]);
    }

    #[test]
    fn a_rotation_with_a_tail_finishes_every_item_once() {
        // 0 -> 1 -> 2 -> 0 is a cycle; 3 waits on 0 from outside it.
        let renames = batch(&[
            ("a.txt", "b.txt"),
            ("b.txt", "c.txt"),
            ("c.txt", "a.txt"),
            ("d.txt", "a.txt"),
        ]);
        let plan = order_batch_renames(&renames);
        let mut finished: Vec<_> = plan
            .iter()
            .filter_map(|step| match *step {
                Direct(i) | Unpark(i) => Some(i),
                Park(_) => None,
            })
            .collect();
        finished.sort_unstable();
        assert_eq!(finished, [0, 1, 2, 3]);
        assert_eq!(plan.iter().filter(|s| matches!(s, Park(_))).count(), 1);
    }

    #[test]
    fn keeping_the_same_name_is_not_a_dependency() {
        assert_eq!(blockers(&batch(&[("a.txt", "a.txt")])), [None]);
    }
}
