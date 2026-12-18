//! When each directory's contents last changed, anywhere below it, for
//! `CheckPathsModified`: a client listing a folder learns that a subfolder's
//! recursive size changed without asking for every size again.

use super::{directory_chain, VolumeIndex};
use std::time::Instant;

#[cfg(test)]
mod tests;

impl VolumeIndex {
    /// A size change or deletion affects all names, even when the journal
    /// reports just one of the file's parents.
    pub(crate) fn mark_record_parents(&mut self, frn: u64, parent: u64, now: Instant) {
        self.mark_modified(Self::normalized_parent_bucket(frn, parent), now);
        if let Some(extras) = self.hardlink_parents.get(&frn).cloned() {
            for extra in extras {
                self.mark_modified(extra, now);
            }
        }
    }

    /// Record that something below `dir` changed at `now`: `dir` and all its
    /// ancestors. Changes applied together share one `now`, so a walk stops
    /// at the first ancestor already marked by the same batch and many
    /// changes in one folder cost little more than one.
    pub(crate) fn mark_modified(&mut self, dir: u64, now: Instant) {
        for current in directory_chain(&self.records, dir) {
            if self.dir_modified_at.insert(current, now) == Some(now) {
                break;
            }
        }
    }
}
