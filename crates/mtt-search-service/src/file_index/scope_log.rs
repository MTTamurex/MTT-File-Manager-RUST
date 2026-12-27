//! Directories whose visibility to a client may have changed, so per-client
//! access scopes can update only those subtrees instead of the whole volume.

use std::collections::VecDeque;

use super::{next_acl_epoch, VolumeIndex};
use crate::access_scope::DescriptorCache;

/// Older changes are dropped; a scope built before them is rebuilt in full.
const MAX_LOGGED_CHANGES: usize = 16_384;

pub(crate) struct ScopeLog {
    /// Identifies this log: changes apply only to scopes built on it.
    id: u64,
    /// Security ids are local to one NTFS volume. A replacement index or
    /// clear gets a fresh cache even if the drive, serial and journal match.
    descriptors: DescriptorCache,
    /// Sequence of the latest change (or of the log's creation).
    seq: u64,
    /// Parent chains can also change outside the scope log, e.g. when a
    /// missing directory is repaired before the journal catches up.
    tree_revision: u64,
    /// Every change after this sequence is still in `changes`.
    floor: u64,
    changes: VecDeque<(u64, u64)>,
}

impl ScopeLog {
    pub(crate) fn new() -> Self {
        // Sequences come from the global epoch counter, so a scope built on
        // another index never matches this one.
        let seq = next_acl_epoch();
        Self {
            id: seq,
            descriptors: DescriptorCache::default(),
            seq,
            tree_revision: 0,
            floor: seq,
            changes: VecDeque::new(),
        }
    }
}

impl VolumeIndex {
    /// The scope sequence is unique across indexes. Track directory edits
    /// separately so file size updates need not invalidate grouped exclusions.
    pub(crate) fn exclusion_version(&self) -> (u64, u64) {
        (self.scope_seq(), self.scope_log.tree_revision)
    }

    pub(super) fn note_directory_edit(&mut self) {
        self.scope_log.tree_revision = self.scope_log.tree_revision.wrapping_add(1);
    }

    /// Directory `frn` was created, moved or had its security changed.
    pub(crate) fn note_scope_change(&mut self, frn: u64) {
        let log = &mut self.scope_log;
        log.seq = next_acl_epoch();
        log.changes.push_back((log.seq, frn));
        if log.changes.len() > MAX_LOGGED_CHANGES {
            if let Some((dropped, _)) = log.changes.pop_front() {
                log.floor = dropped;
            }
        }
    }

    /// Sequence a scope built now is current at.
    pub(crate) fn scope_seq(&self) -> u64 {
        self.scope_log.seq
    }

    /// Identity of this index's log; a scope built on another index (one
    /// this index replaced) is rebuilt instead of updated.
    pub(crate) fn scope_log_id(&self) -> u64 {
        self.scope_log.id
    }

    pub(crate) fn descriptors(&self) -> &DescriptorCache {
        &self.scope_log.descriptors
    }

    /// Directories changed after `seq`, or `None` when that is no longer
    /// known (the scope must be rebuilt).
    #[cfg(test)]
    pub(crate) fn scope_changes_since(&self, seq: u64) -> Option<Vec<u64>> {
        self.pending_scope_changes(seq).map(Iterator::collect)
    }

    /// Changes after `seq` without copying the log, or `None` for lost history.
    pub(crate) fn pending_scope_changes(
        &self,
        seq: u64,
    ) -> Option<impl ExactSizeIterator<Item = u64> + '_> {
        let log = &self.scope_log;
        if seq < log.floor || seq > log.seq {
            return None;
        }
        let start = log.changes.partition_point(|(change, _)| *change <= seq);
        Some(log.changes.range(start..).map(|(_, frn)| *frn))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_listed_after_a_sequence_until_dropped() {
        let mut index = VolumeIndex::empty('C');
        let start = index.scope_seq();
        assert_eq!(index.scope_changes_since(start), Some(vec![]));
        index.note_scope_change(10);
        let middle = index.scope_seq();
        index.note_scope_change(11);
        assert_eq!(index.scope_changes_since(start), Some(vec![10, 11]));
        assert_eq!(index.scope_changes_since(middle), Some(vec![11]));
        assert_eq!(index.scope_changes_since(index.scope_seq()), Some(vec![]));

        for frn in 0..MAX_LOGGED_CHANGES as u64 {
            index.note_scope_change(frn);
        }
        assert_eq!(index.scope_changes_since(start), None, "dropped");
        assert!(VolumeIndex::empty('C').scope_changes_since(start).is_none());
    }

    #[test]
    fn each_index_and_each_clear_starts_a_new_log() {
        let mut index = VolumeIndex::empty('C');
        let first = index.scope_log_id();
        assert_ne!(VolumeIndex::empty('C').scope_log_id(), first);
        index.clear();
        assert_ne!(index.scope_log_id(), first);
    }
}
