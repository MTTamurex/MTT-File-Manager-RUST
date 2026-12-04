//! Applying a file's authoritative set of hardlink names to the index.

use super::{FileRecord, VolumeIndex};
use crate::mft_reader::FileLink;

impl VolumeIndex {
    /// Replace the names of file `frn` with `links` read from the MFT.
    ///
    /// Keeps the current primary parent when it still holds a name, so a
    /// refresh does not churn the displayed path. Returns `true` when the
    /// index changed.
    pub fn set_file_links(&mut self, frn: u64, links: &[FileLink]) -> bool {
        let Some(record) = self.records.get(&frn).copied() else {
            return false;
        };
        if record.is_dir() || links.is_empty() {
            return false;
        }

        let primary = links
            .iter()
            .find(|link| link.parent_frn == record.parent_ref)
            .unwrap_or(&links[0]);
        let mut extras: Vec<u64> = links
            .iter()
            .map(|link| link.parent_frn)
            .filter(|&parent| parent != primary.parent_frn && parent != 0 && parent != frn)
            .collect();
        extras.sort_unstable();
        extras.dedup();

        let mut old_extras = self.hardlink_parents.get(&frn).cloned().unwrap_or_default();
        old_extras.sort_unstable();
        let name_unchanged = self.names.try_get(record.name_ref()) == Some(primary.name.as_str());
        if record.parent_ref == primary.parent_frn && name_unchanged && old_extras == extras {
            return false;
        }

        let name_ref = if name_unchanged {
            record.name_ref()
        } else {
            match self.names.insert(&primary.name) {
                Some(name_ref) => name_ref,
                None => return false,
            }
        };

        self.invalidate_totals(frn);
        let bucket = |parent: u64| Self::normalized_parent_bucket(frn, parent);
        let old_buckets: Vec<u64> = std::iter::once(record.parent_ref)
            .chain(old_extras.iter().copied())
            .map(bucket)
            .collect();
        let new_buckets: Vec<u64> = std::iter::once(primary.parent_frn)
            .chain(extras.iter().copied())
            .map(bucket)
            .collect();
        let now = std::time::Instant::now();
        for &parent in old_buckets.iter().filter(|p| !new_buckets.contains(p)) {
            self.children.remove_child(parent, frn);
            self.dir_modified_at.insert(parent, now);
        }
        for &parent in new_buckets.iter().filter(|p| !old_buckets.contains(p)) {
            self.children.add_child(parent, frn);
            self.dir_modified_at.insert(parent, now);
        }

        self.records.insert(
            frn,
            FileRecord {
                parent_ref: primary.parent_frn,
                name_offset: name_ref.offset,
                name_len: name_ref.len,
                ..record
            },
        );
        if extras.is_empty() {
            self.hardlink_parents.remove(&frn);
        } else {
            self.hardlink_parents.insert(frn, extras);
        }

        self.invalidate_totals(frn);
        self.pending_removals.remove(&frn);
        self.pending_additions.insert(frn);
        self.binary_dirty = true;
        true
    }
}

#[cfg(test)]
#[path = "links_tests.rs"]
mod tests;
