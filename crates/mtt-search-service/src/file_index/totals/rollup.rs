//! Build the table from sequential record scans, without a random record
//! lookup for every child or a parent-chain walk for every file.

use super::{DirectoryTotals, HashMap, HashSet, Totals, VolumeIndex};

impl DirectoryTotals {
    pub(super) fn build(index: &VolumeIndex) -> Self {
        let mut table = Self {
            values: HashMap::with_capacity(index.children.parent_count_hint()),
            cyclic: HashSet::new(),
        };
        let mut remaining = HashMap::<u64, usize>::new();
        for (&frn, record) in &index.records {
            // The root's own MFT record is not a child of the volume.
            let Some(parent) = VolumeIndex::primary_parent(frn, record) else {
                continue;
            };
            let direct = table.values.entry(parent).or_default();
            if record.is_dir() {
                direct.folders += 1;
                *remaining.entry(parent).or_default() += 1;
            } else {
                direct.add(Totals::file(record.size));
            }
        }
        // Only hardlinked files need a second lookup. Extra parents are
        // unique and sanitized when the reverse index is built.
        for (&frn, extras) in &index.hardlink_parents {
            let Some(record) = index.records.get(&frn).filter(|r| !r.is_dir()) else {
                continue;
            };
            let primary = VolumeIndex::normalized_parent_bucket(frn, record.parent_ref);
            for &parent in extras {
                if parent != primary {
                    table
                        .values
                        .entry(parent)
                        .or_default()
                        .add(Totals::file(record.size));
                }
            }
        }

        // Start only at original leaves. Keep completed parents in `remaining`
        // with count zero so the scan cannot process them a second time.
        for (&leaf, record) in &index.records {
            if !record.is_dir() || remaining.contains_key(&leaf) {
                continue;
            }
            let mut dir = leaf;
            let mut next = VolumeIndex::primary_parent(dir, record);
            while let Some(parent) = next {
                if let Some(contents) = table.values.get(&dir).copied() {
                    table.values.get_mut(&parent).unwrap().add(contents);
                }
                let pending = remaining.get_mut(&parent).unwrap();
                *pending -= 1;
                if *pending != 0 {
                    break;
                }
                // Keep an orphan's totals locally. A later journal event
                // can reattach its entire subtree in one operation.
                dir = parent;
                next = index
                    .records
                    .get(&dir)
                    .filter(|r| r.is_dir())
                    .and_then(|r| VolumeIndex::primary_parent(dir, r));
            }
        }
        // Each directory has at most one parent. Only members of a cycle
        // can still be waiting for children after all leaves were consumed.
        for (dir, count) in remaining {
            if count != 0 {
                table.cyclic.insert(dir);
                table.values.remove(&dir);
            }
        }
        table
    }
}

impl VolumeIndex {
    /// No valid NTFS tree needs this path. In an inconsistent snapshot a
    /// back edge counts as a directory, but never visits its contents twice.
    pub(super) fn walk_cycle(&self, root: u64, hidden: HashSet<u64>) -> Totals {
        let mut total = Totals::default();
        let mut visited = HashSet::new();
        let mut stack = vec![root];
        while let Some(dir) = stack.pop() {
            if !visited.insert(dir) {
                continue;
            }
            for &child in self.children.get(dir).unwrap_or_default() {
                let Some(record) = self.records.get(&child) else {
                    continue;
                };
                let primary = Self::primary_parent(child, record) == Some(dir);
                if record.is_dir() {
                    if primary {
                        total.folders += 1;
                        if !hidden.contains(&child) {
                            stack.push(child);
                        }
                    }
                } else if primary || self.has_extra_hardlink_name(child, dir) {
                    total.add(Totals::file(record.size));
                }
            }
        }
        total
    }
}
