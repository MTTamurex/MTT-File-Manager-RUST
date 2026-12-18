//! Applying a file's authoritative set of hardlink names to the index.

use super::{FileRecord, VolumeIndex};
use crate::mft_reader::FileLink;

impl VolumeIndex {
    /// Called after name allocation succeeds, while the old record and its
    /// complete set of names can still be subtracted from the totals.
    pub(super) fn begin_replacement(
        &mut self,
        frn: u64,
        old: Option<FileRecord>,
        is_dir: bool,
    ) -> Option<FileRecord> {
        let record = old?;
        self.detach_totals(frn);
        if record.is_dir() == is_dir {
            return Some(record);
        }
        // A file cannot become a directory. The MFT slot was reused, so
        // neither the old metrics nor any old names belong to this record.
        self.retire_record(frn, record);
        None
    }

    pub(super) fn retire_record(&mut self, frn: u64, record: FileRecord) {
        self.remove_child_edge(record.parent_ref, frn);
        if let Some(extras) = self.hardlink_parents.remove(&frn) {
            for parent in extras {
                self.remove_child_edge(parent, frn);
            }
        }
        self.pending_size_refresh.remove(&frn);
        self.pending_link_refresh.remove(&frn);
        self.dir_security_ids.remove(&frn);
        self.pending_security_ids.remove(&frn);
    }

    /// Both bulk and journal inserts can see multiple names. Only files
    /// retain their previous parent when another name is discovered.
    pub(super) fn insert_name(&mut self, frn: u64, parent: u64, old: Option<FileRecord>) {
        if let Some(record) = old {
            if record.parent_ref == parent {
                return;
            }
            if record.is_dir() {
                self.remove_child_edge(record.parent_ref, frn);
            } else {
                let extras = self.hardlink_parents.entry(frn).or_default();
                // The previous name already has a child edge in this bucket.
                // Preserve it even when the old root reference was zero or self.
                extras.push(Self::normalized_parent_bucket(frn, record.parent_ref));
                self.sanitize_hardlink_entry(frn);
            }
        }
        self.add_child_edge(parent, frn);
    }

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
        let primary_bucket = Self::normalized_parent_bucket(frn, primary.parent_frn);
        let mut extras: Vec<u64> = links
            .iter()
            .map(|link| link.parent_frn)
            .filter(|&parent| parent != primary_bucket && parent != 0 && parent != frn)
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

        self.detach_totals(frn);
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
            self.mark_modified(parent, now);
        }
        for &parent in new_buckets.iter().filter(|p| !old_buckets.contains(p)) {
            self.children.add_child(parent, frn);
            self.mark_modified(parent, now);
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

        self.attach_totals(frn);
        self.pending_removals.remove(&frn);
        self.pending_additions.insert(frn);
        self.binary_dirty = true;
        true
    }
}

#[cfg(test)]
#[path = "links_tests.rs"]
mod tests;
