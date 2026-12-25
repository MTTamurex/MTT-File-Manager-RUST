use std::collections::HashSet;
use std::time::Instant;

use crate::access_scope::{AccessSnapshot, IndexedVolume};
use crate::file_index::{IndexState, VolumeIndex};

/// A live probe runs without the index lock. During that window the journal
/// can finish an entire update, leaving `journal_refresh_in_progress` false
/// again but invalidating a cached access decision or an observed empty folder.
pub(super) struct LookupStart {
    pub(super) serial: u32,
    snapshot: AccessSnapshot,
    started: Instant,
}

impl LookupStart {
    pub(super) fn volume(&self) -> &IndexedVolume {
        &self.snapshot.volume
    }

    pub(super) fn capture(index: &VolumeIndex) -> Self {
        Self {
            serial: index.volume_serial,
            snapshot: AccessSnapshot::capture(index),
            started: Instant::now(),
        }
    }

    pub(super) fn check_scope(&self, index: &VolumeIndex) -> Result<(), &'static str> {
        if !matches!(index.state, IndexState::Ready)
            || !index.sizes_loaded
            || index.journal_refresh_in_progress
            || index.volume_serial != self.serial
        {
            return Err("Index refresh pending");
        }
        // Deletions can detach a branch without adding a scope-log entry.
        // Any directory edit on the volume finished during this lookup, which
        // is routine on a busy drive: retry just this lookup, since clients
        // pause the entire volume after `Index refresh pending`.
        if !self.snapshot.current(index) {
            return Err("Live path validation failed");
        }
        Ok(())
    }

    pub(super) fn check_empty(&self, index: &VolumeIndex, frn: u64) -> Result<(), &'static str> {
        if index
            .dir_modified_at
            .get(&frn)
            .is_some_and(|time| *time >= self.started)
        {
            // Retry just this path, without pausing its entire volume.
            return Err("Live path validation failed");
        }
        Ok(())
    }
}

/// Called while the index read/write guard is held. Checking before live-path
/// I/O is insufficient: another journal buffer may be applied during that I/O.
///
/// The contents of `excluded` directories (those the client cannot list) are
/// not counted.
pub(super) fn summary(
    index: &VolumeIndex,
    frn: u64,
    excluded: Option<&HashSet<u64>>,
) -> Result<(u64, u64, u64, u64), &'static str> {
    if index.journal_refresh_in_progress {
        return Err("Index refresh pending");
    }
    Ok(match excluded {
        Some(excluded) => index.folder_tree_summary_excluding(frn, excluded),
        None => crate::mft_reader::folder_size_for_service(index, frn),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finished_updates_invalidate_old_scope_or_only_the_affected_empty_probe() {
        let mut index = VolumeIndex::empty('C');
        index.state = IndexState::Ready;
        index.sizes_loaded = true;
        let start = LookupStart::capture(&index);
        index.mark_modified(10, Instant::now());
        assert_eq!(start.check_scope(&index), Ok(()));
        assert_eq!(
            start.check_empty(&index, 10),
            Err("Live path validation failed")
        );
        assert_eq!(start.check_empty(&index, 11), Ok(()));
        index.note_scope_change(11);
        // A per-lookup race is retried alone; it must not pause the volume.
        assert_eq!(
            start.check_scope(&index),
            Err("Live path validation failed")
        );
        let next = LookupStart::capture(&index);
        index.journal_refresh_in_progress = true;
        assert_eq!(next.check_scope(&index), Err("Index refresh pending"));
    }

    #[test]
    fn deleting_an_indexed_parent_invalidates_an_in_flight_lookup() {
        let mut index = VolumeIndex::empty('C');
        index.state = IndexState::Ready;
        index.sizes_loaded = true;
        assert!(index.insert_record(10, "parent", 5, true, false));
        assert!(index.insert_record(11, "child", 10, true, false));
        let start = LookupStart::capture(&index);
        index.remove_record(10);
        assert!(index.records.get(&11).is_some());
        assert_eq!(
            start.check_scope(&index),
            Err("Live path validation failed")
        );
    }

    #[test]
    fn partial_journal_snapshot_is_rejected_until_the_reader_catches_up() {
        let mut index = VolumeIndex::empty('C');
        assert!(index.insert_record(10, "Folder", 5, true, false));
        assert!(index.insert_record(20, "file.bin", 10, false, false));
        index.records.get_mut(&20).unwrap().size = 10;
        index.journal_refresh_in_progress = true;
        assert_eq!(summary(&index, 5, None), Err("Index refresh pending"));
        assert_eq!(summary(&index, 10, None), Err("Index refresh pending"));

        index.journal_refresh_in_progress = false;
        assert_eq!(summary(&index, 5, None).unwrap().0, 10);
        assert_eq!(summary(&index, 10, None).unwrap().0, 10);
    }

    #[test]
    fn an_empty_indexed_subtree_is_not_proof_that_the_journal_is_caught_up() {
        let mut index = VolumeIndex::empty('C');
        index.journal_refresh_in_progress = true;
        assert!(summary(&index, 5, None).is_err());
        index.clear();
        assert!(!index.journal_refresh_in_progress);
        assert_eq!(summary(&index, 5, None).unwrap().0, 0);
    }

    #[test]
    fn excluded_directories_count_as_folders_without_their_contents() {
        let mut index = VolumeIndex::empty('C');
        assert!(index.insert_record(10, "open", 5, true, false));
        assert!(index.insert_record(11, "private", 5, true, false));
        assert!(index.insert_record(12, "inner", 11, true, false));
        assert!(index.insert_record(20, "a.bin", 10, false, false));
        assert!(index.insert_record(21, "b.bin", 12, false, false));
        index.records.get_mut(&20).unwrap().size = 3;
        index.records.get_mut(&21).unwrap().size = 40;

        assert_eq!(summary(&index, 5, None).unwrap(), (43, 2, 3, 0));
        let excluded = HashSet::from([11]);
        assert_eq!(summary(&index, 5, Some(&excluded)).unwrap(), (3, 1, 2, 0));
    }
}
