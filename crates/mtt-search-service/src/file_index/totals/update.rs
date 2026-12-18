//! Incremental edits are made under the same write guard as the records.
//! A move transfers the subtree summary, without visiting any descendants.

use std::time::Instant;

use super::{directory_chain, Totals, VolumeIndex};

enum Edit {
    Detach,
    Attach,
}

fn parents(frn: u64, primary: u64, extras: Option<&Vec<u64>>) -> impl Iterator<Item = u64> + '_ {
    // Match the initial rollup: a normalized root record is never its own
    // child, even if an inconsistent snapshot gives it a file's attributes.
    (primary != frn).then_some(primary).into_iter().chain(
        extras
            .into_iter()
            .flatten()
            .copied()
            .filter(move |&p| p != primary),
    )
}

impl VolumeIndex {
    /// Before replacing a record or changing its hardlink parents.
    pub(in crate::file_index) fn detach_totals(&mut self, frn: u64) {
        self.update_totals(frn, Edit::Detach);
    }

    /// After the record and all its new parents are in place.
    pub(in crate::file_index) fn attach_totals(&mut self, frn: u64) {
        self.update_totals(frn, Edit::Attach);
    }

    /// Metric refreshes already have the parent and both sizes. Change only
    /// the two affected counters and mark the same ancestors in one walk.
    pub(in crate::file_index) fn apply_size_change(
        &mut self,
        frn: u64,
        parent_ref: u64,
        old_size: u64,
        new_size: u64,
        now: Instant,
    ) {
        let Some(table) = self
            .subtree_totals
            .get_mut()
            .filter(|_| old_size != new_size)
        else {
            self.mark_record_parents(frn, parent_ref, now);
            return;
        };
        let primary = Self::normalized_parent_bucket(frn, parent_ref);
        for parent in parents(frn, primary, self.hardlink_parents.get(&frn)) {
            let mut mark = true;
            for dir in directory_chain(&self.records, parent) {
                // All names count even if another edit already marked the
                // common ancestors during this refresh.
                if mark {
                    mark = self.dir_modified_at.insert(dir, now) != Some(now);
                }
                if let Some(value) = table.values.get_mut(&dir) {
                    // Like `Totals::subtract`: an inconsistent snapshot must
                    // not wrap a release build's totals to near u64::MAX.
                    value.size =
                        value.size.saturating_sub(u128::from(old_size)) + u128::from(new_size);
                    value.zero_size = value.zero_size.saturating_sub(u64::from(old_size == 0))
                        + u64::from(new_size == 0);
                } else {
                    debug_assert!(table.cyclic.contains(&dir));
                }
            }
        }
    }

    fn update_totals(&mut self, frn: u64, edit: Edit) {
        let Some(table) = self.subtree_totals.get_mut() else {
            return; // Bulk construction has no per-record ancestor work.
        };
        let Some(record) = self.records.get(&frn) else {
            return;
        };
        let primary = Self::normalized_parent_bucket(frn, record.parent_ref);
        let contribution = if record.is_dir() {
            if table.cyclic.contains(&frn) {
                // Removing an edge from a cycle changes how the component
                // must be folded. Rebuild once from the repaired records.
                self.clear_totals();
                return;
            }
            let mut contents = table.get(frn);
            contents.folders += 1;
            contents
        } else {
            Totals::file(record.size)
        };
        let extras = self.hardlink_parents.get(&frn).filter(|_| !record.is_dir());
        for parent in parents(frn, primary, extras) {
            for dir in directory_chain(&self.records, parent) {
                if dir == frn && record.is_dir() {
                    // An inconsistent move below a descendant created a cycle.
                    self.subtree_totals.take();
                    return;
                }
                if table.cyclic.contains(&dir) {
                    break;
                }
                let value = table.values.entry(dir).or_default();
                match edit {
                    Edit::Attach => value.add(contribution),
                    Edit::Detach => {
                        value.subtract(contribution);
                        if value.files == 0 && value.folders == 0 {
                            table.values.remove(&dir);
                        }
                    }
                }
            }
        }
    }
}
