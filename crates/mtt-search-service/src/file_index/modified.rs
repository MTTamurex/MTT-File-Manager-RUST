//! When each directory's contents last changed, anywhere below it, for
//! `CheckPathsModified`: a client listing a folder learns that a subfolder's
//! recursive size changed without asking for every size again.

use super::VolumeIndex;
use std::time::Instant;

#[cfg(test)]
mod tests;

/// Bounds walks up malformed (cyclic) parent chains.
const MAX_DEPTH: usize = 4096;

impl VolumeIndex {
    /// Record that something below `dir` changed at `now`: `dir` and all its
    /// ancestors. Changes applied together share one `now`, so a walk stops
    /// at the first ancestor already marked by the same batch and many
    /// changes in one folder cost little more than one.
    pub(crate) fn mark_modified(&mut self, dir: u64, now: Instant) {
        let mut current = dir;
        for _ in 0..MAX_DEPTH {
            if self.dir_modified_at.insert(current, now) == Some(now) {
                break;
            }
            let Some(directory) = self.records.get(&current) else {
                break;
            };
            if !directory.is_dir() {
                break;
            }
            let parent = Self::normalized_parent_bucket(current, directory.parent_ref);
            if parent == current {
                break;
            }
            current = parent;
        }
    }
}
