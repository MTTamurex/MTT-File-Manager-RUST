//! Full-volume snapshot builder for disk usage analysis.
//!
//! Copies the live in-memory MFT/USN index of one NTFS volume into a
//! serializable snapshot, limited to what the requesting user can list.
//! Performs no disk I/O; the only cost is the O(n) copy under the
//! per-volume read lock.

use crate::file_index::{FileRecord, IndexState, VolumeIndex};
use crate::volume_indices::VolumeIndexHandle;
use mtt_search_protocol::{
    validate_disk_analysis_record_count, DiskAnalysisRecord, DiskAnalysisSnapshot, RestrictedSpace,
    DISK_ANALYSIS_BUSY_ERROR, DISK_ANALYSIS_REFRESHING_ERROR, MAX_DISK_ANALYSIS_PAYLOAD_BYTES,
};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

static SNAPSHOT_ACTIVE: AtomicBool = AtomicBool::new(false);
const ROOT_FRN: u64 = 5;

pub struct SnapshotPermit;

impl Drop for SnapshotPermit {
    fn drop(&mut self) {
        SNAPSHOT_ACTIVE.store(false, Ordering::Release);
    }
}

pub fn try_acquire_snapshot() -> Result<SnapshotPermit, String> {
    SNAPSHOT_ACTIVE
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .map(|_| SnapshotPermit)
        .map_err(|_| DISK_ANALYSIS_BUSY_ERROR.to_string())
}

fn to_record(
    vol: &VolumeIndex,
    frn: u64,
    record: &FileRecord,
) -> Result<DiskAnalysisRecord, String> {
    let name = vol
        .names
        .try_get(record.name_ref())
        .ok_or_else(|| format!("Invalid NameRef for FRN {frn}"))?;
    Ok(DiskAnalysisRecord {
        frn,
        parent_frn: record.parent_ref,
        name: name.to_string(),
        size: record.size,
        allocated_size: record.allocated_size,
        is_dir: record.is_dir(),
        // Junction targets have no child records under the junction
        // FRN. Reparse directories that do have indexed children
        // (notably cloud folders) must remain traversable so folder
        // totals match the regular FolderSize request.
        is_reparse: vol.reparse_points.contains(&frn)
            && vol
                .children
                .get(frn)
                .is_none_or(|children| children.is_empty()),
    })
}

/// Whether each directory's contents may be sent: `true` when it is
/// reachable from the root through primary names without passing through an
/// `excluded` directory. Orphaned and cyclic directories never reach the
/// root, so they stay hidden; directories missing from the map are hidden.
///
/// Works from one linear pass over the records plus a parent map of the
/// directories only, instead of looking every record up while walking the
/// tree.
fn open_dirs(vol: &VolumeIndex, excluded: &HashSet<u64>) -> HashMap<u64, bool> {
    // Every directory but the root, which is decided up front.
    let parents: HashMap<u64, u64> = vol
        .records
        .iter()
        .filter(|(_, record)| record.is_dir())
        .filter_map(|(&frn, record)| Some((frn, VolumeIndex::primary_parent(frn, record)?)))
        .collect();

    // `true`: open. `false`: hidden, or still being resolved (a directory
    // met again on its own chain is in a cycle and stays hidden).
    let mut decided: HashMap<u64, bool> = HashMap::with_capacity(parents.len() + 1);
    decided.insert(ROOT_FRN, !excluded.contains(&ROOT_FRN));
    let mut chain = Vec::new();
    for &dir in parents.keys() {
        let mut current = dir;
        let mut open = loop {
            if let Some(&open) = decided.get(&current) {
                break open;
            }
            decided.insert(current, false);
            chain.push(current);
            match parents.get(&current) {
                Some(&parent) => current = parent,
                // A parent that is not an indexed directory.
                None => break false,
            }
        };
        // Resolve from the top of the chain down.
        while let Some(frn) = chain.pop() {
            open = open && !excluded.contains(&frn);
            decided.insert(frn, open);
        }
    }
    decided
}

/// Records listed in an open directory (see [`open_dirs`]); directories in
/// `excluded` are sent by name only. Everything else counts toward the
/// restricted totals.
fn visible_records(
    vol: &VolumeIndex,
    excluded: &HashSet<u64>,
) -> Result<(Vec<DiskAnalysisRecord>, RestrictedSpace), String> {
    let open = open_dirs(vol, excluded);
    let mut records = Vec::new();
    let mut restricted = RestrictedSpace::default();
    let (mut visible_size, mut visible_allocated) = (0u64, 0u64);
    let (mut total_size, mut total_allocated) = (0u64, 0u64);
    for (&frn, record) in vol.records.iter() {
        if !record.is_dir() {
            total_size = total_size.saturating_add(record.size);
            total_allocated = total_allocated.saturating_add(record.allocated_size);
        }
        let listed = match VolumeIndex::primary_parent(frn, record) {
            Some(parent) => open.get(&parent) == Some(&true),
            None => frn == ROOT_FRN,
        };
        if !listed {
            continue;
        }
        records.push(to_record(vol, frn, record)?);
        if !record.is_dir() {
            visible_size = visible_size.saturating_add(record.size);
            visible_allocated = visible_allocated.saturating_add(record.allocated_size);
        } else if excluded.contains(&frn) {
            restricted.dir_frns.push(frn);
        }
    }
    if excluded.contains(&ROOT_FRN) && !restricted.dir_frns.contains(&ROOT_FRN) {
        restricted.dir_frns.push(ROOT_FRN);
    }
    restricted.size = total_size.saturating_sub(visible_size);
    restricted.allocated_size = total_allocated.saturating_sub(visible_allocated);
    Ok((records, restricted))
}

/// Copy the live records of the volume into a client-facing snapshot.
/// With `excluded`, the contents of those directories (the ones the client
/// cannot list) are withheld and only their totals are reported.
///
/// The read lock is held only for the duration of the copy; serialization
/// happens afterwards on the caller side so the USN writer is not blocked
/// while the payload is encoded and written to the pipe.
pub fn build_snapshot(
    handle: &VolumeIndexHandle,
    excluded: Option<&HashSet<u64>>,
) -> Result<DiskAnalysisSnapshot, String> {
    let vol = handle.read();
    if !matches!(vol.state, IndexState::Ready) {
        return Err("Volume not ready".to_string());
    }
    if !vol.sizes_loaded {
        return Err("Sizes not loaded".to_string());
    }
    // Queued FRNs may remain pending indefinitely when an open-by-ID probe
    // is temporarily unavailable. They do not make the read-locked index
    // unsafe to snapshot. Only block while a drained batch is actively
    // being read and has not yet been applied.
    if vol.size_refresh_in_progress {
        return Err(DISK_ANALYSIS_REFRESHING_ERROR.to_string());
    }
    validate_disk_analysis_record_count(vol.records.len())?;

    // Bincode's fixed fields plus enum/vector framing fit comfortably in
    // this conservative per-record allowance. Reject before cloning names.
    let mut estimated_payload = 64usize;
    for (frn, record) in vol.records.iter() {
        let name = vol
            .names
            .try_get(record.name_ref())
            .ok_or_else(|| format!("Invalid NameRef for FRN {frn}"))?;
        estimated_payload = estimated_payload
            .checked_add(64)
            .and_then(|size| size.checked_add(name.len()))
            .ok_or_else(|| "Disk analysis payload size overflow".to_string())?;
        if estimated_payload > MAX_DISK_ANALYSIS_PAYLOAD_BYTES {
            return Err(format!(
                "Disk analysis payload too large (estimated {} bytes, max {})",
                estimated_payload, MAX_DISK_ANALYSIS_PAYLOAD_BYTES
            ));
        }
    }

    let (records, restricted) = match excluded {
        Some(excluded) => visible_records(&vol, excluded)?,
        None => (
            vol.records
                .iter()
                .map(|(frn, record)| to_record(&vol, *frn, record))
                .collect::<Result<_, _>>()?,
            RestrictedSpace::default(),
        ),
    };
    Ok(DiskAnalysisSnapshot {
        drive_letter: vol.drive_letter,
        records,
        restricted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_index::{IndexState, VolumeIndex};

    fn ready_index() -> VolumeIndexHandle {
        let mut index = VolumeIndex::empty('C');
        assert!(index.insert_record(5, "", 5, true, false));
        assert!(index.insert_record(10, "sparse.bin", 5, false, false));
        let record = index.records.get_mut(&10).unwrap();
        record.size = 1 << 40;
        record.allocated_size = 8_192;
        index.state = IndexState::Ready;
        index.sizes_loaded = true;
        crate::volume_indices::handle_from(index)
    }

    #[test]
    fn snapshot_preserves_logical_and_allocated_sizes() {
        let snapshot = build_snapshot(&ready_index(), None).unwrap();
        let record = snapshot
            .records
            .iter()
            .find(|record| record.frn == 10)
            .unwrap();
        assert_eq!(record.size, 1 << 40);
        assert_eq!(record.allocated_size, 8_192);
    }

    #[test]
    fn snapshot_keeps_reparse_directories_with_indexed_children_traversable() {
        let handle = ready_index();
        {
            let mut index = handle.write();
            assert!(index.insert_record(20, "cloud", 5, true, true));
            assert!(index.insert_record(21, "online.bin", 20, false, false));
            assert!(index.insert_record(30, "junction", 5, true, true));
        }

        let snapshot = build_snapshot(&handle, None).unwrap();
        let cloud = snapshot
            .records
            .iter()
            .find(|record| record.frn == 20)
            .unwrap();
        let junction = snapshot
            .records
            .iter()
            .find(|record| record.frn == 30)
            .unwrap();
        assert!(!cloud.is_reparse);
        assert!(junction.is_reparse);
    }

    #[test]
    fn restricted_directory_is_sent_by_name_and_its_contents_are_totalled() {
        let handle = ready_index();
        {
            let mut index = handle.write();
            assert!(index.insert_record(20, "private", 5, true, false));
            assert!(index.insert_record(21, "inner", 20, true, false));
            assert!(index.insert_record(22, "secret.bin", 21, false, false));
            let record = index.records.get_mut(&22).unwrap();
            record.size = 300;
            record.allocated_size = 4_096;
        }

        let snapshot = build_snapshot(&handle, Some(&HashSet::from([20]))).unwrap();
        let frns: HashSet<u64> = snapshot.records.iter().map(|record| record.frn).collect();
        assert_eq!(frns, HashSet::from([5, 10, 20]));
        assert_eq!(snapshot.restricted.dir_frns, vec![20]);
        assert_eq!(snapshot.restricted.size, 300);
        assert_eq!(snapshot.restricted.allocated_size, 4_096);

        let full = build_snapshot(&handle, None).unwrap();
        assert_eq!(full.records.len(), 5);
        assert_eq!(full.restricted, RestrictedSpace::default());
    }

    fn set_size(handle: &VolumeIndexHandle, frn: u64, size: u64) {
        let mut index = handle.write();
        let record = index.records.get_mut(&frn).unwrap();
        record.size = size;
        record.allocated_size = size;
    }

    #[test]
    fn orphaned_and_cyclic_directories_stay_hidden() {
        let handle = ready_index();
        {
            let mut index = handle.write();
            assert!(index.insert_record(30, "orphan", 999, true, false));
            assert!(index.insert_record(31, "lost.bin", 30, false, false));
            assert!(index.insert_record(40, "cyc1", 41, true, false));
            assert!(index.insert_record(41, "cyc2", 40, true, false));
            assert!(index.insert_record(42, "loop.bin", 41, false, false));
            assert!(index.insert_record(50, "open", 5, true, false));
            assert!(index.insert_record(51, "shown.bin", 50, false, false));
        }
        set_size(&handle, 31, 7);
        set_size(&handle, 42, 11);
        set_size(&handle, 51, 13);

        let snapshot = build_snapshot(&handle, Some(&HashSet::new())).unwrap();
        let frns: HashSet<u64> = snapshot.records.iter().map(|record| record.frn).collect();
        assert_eq!(frns, HashSet::from([5, 10, 50, 51]));
        assert!(snapshot.restricted.dir_frns.is_empty());
        assert_eq!(snapshot.restricted.size, 18);
    }

    #[test]
    fn nested_restricted_directory_is_listed_once_under_its_open_parent() {
        let handle = ready_index();
        {
            let mut index = handle.write();
            assert!(index.insert_record(20, "outer", 5, true, false));
            assert!(index.insert_record(21, "inner", 20, true, false));
            assert!(index.insert_record(22, "deep", 21, true, false));
            assert!(index.insert_record(23, "deep.bin", 22, false, false));
            assert!(index.insert_record(24, "outer.bin", 20, false, false));
        }
        set_size(&handle, 23, 100);
        set_size(&handle, 24, 1);

        // `deep` sits below `inner`: it is hidden with it, not listed.
        let snapshot = build_snapshot(&handle, Some(&HashSet::from([21, 22]))).unwrap();
        let frns: HashSet<u64> = snapshot.records.iter().map(|record| record.frn).collect();
        assert_eq!(frns, HashSet::from([5, 10, 20, 21, 24]));
        assert_eq!(snapshot.restricted.dir_frns, vec![21]);
        assert_eq!(snapshot.restricted.size, 100);
    }

    #[test]
    fn hardlinked_file_follows_its_primary_parent_only() {
        let handle = ready_index();
        {
            let mut index = handle.write();
            assert!(index.insert_record(20, "private", 5, true, false));
            assert!(index.insert_record(21, "public", 5, true, false));
            // The latest name becomes primary: `private`. The name in
            // `public` stays as an extra parent.
            assert!(index.insert_record(22, "shared.bin", 21, false, false));
            assert!(index.insert_record(22, "shared.bin", 20, false, false));
            assert_eq!(index.records.get(&22).unwrap().parent_ref, 20);
            assert_eq!(index.hardlink_parents.get(&22), Some(&vec![21]));
        }
        set_size(&handle, 22, 42);

        let hidden = build_snapshot(&handle, Some(&HashSet::from([20]))).unwrap();
        assert!(hidden.records.iter().all(|record| record.frn != 22));
        assert_eq!(hidden.restricted.size, 42);

        let open = build_snapshot(&handle, Some(&HashSet::new())).unwrap();
        assert_eq!(open.records.iter().filter(|r| r.frn == 22).count(), 1);
        assert_eq!(open.restricted.size, 0);
    }

    #[test]
    fn restricted_root_sends_only_the_root() {
        let snapshot = build_snapshot(&ready_index(), Some(&HashSet::from([ROOT_FRN]))).unwrap();
        let frns: Vec<u64> = snapshot.records.iter().map(|record| record.frn).collect();
        assert_eq!(frns, vec![ROOT_FRN]);
        assert_eq!(snapshot.restricted.dir_frns, vec![ROOT_FRN]);
        assert_eq!(snapshot.restricted.size, 1 << 40);
    }

    #[test]
    fn snapshot_allows_queued_size_refresh() {
        let handle = ready_index();
        handle.write().pending_size_refresh.insert(10);
        assert!(build_snapshot(&handle, None).is_ok());
    }

    #[test]
    fn snapshot_rejects_size_refresh_in_progress() {
        let handle = ready_index();
        handle.write().size_refresh_in_progress = true;
        assert!(build_snapshot(&handle, None)
            .unwrap_err()
            .contains("being refreshed"));
    }

    #[test]
    fn snapshot_permit_is_non_blocking_and_released_on_drop() {
        let first = try_acquire_snapshot().unwrap();
        assert!(try_acquire_snapshot().is_err());
        drop(first);
        assert!(try_acquire_snapshot().is_ok());
    }
}
