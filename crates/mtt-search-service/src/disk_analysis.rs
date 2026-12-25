//! Full-volume snapshot builder for disk usage analysis.
//!
//! Copies the live in-memory MFT/USN index of one NTFS volume into a
//! serializable snapshot, limited to what the requesting user can list.
//! Performs no disk I/O; the only cost is the O(n) copy under the
//! per-volume read lock.

use crate::access_scope::ClientScope;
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
/// The permission snapshot must still cover the directory tree being copied.
///
/// The read lock is held only for the duration of the copy; serialization
/// happens afterwards on the caller side so the USN writer is not blocked
/// while the payload is encoded and written to the pipe.
pub fn build_snapshot(
    handle: &VolumeIndexHandle,
    scope: &ClientScope,
) -> Result<DiskAnalysisSnapshot, String> {
    let vol = handle.read();
    let excluded: Option<&HashSet<u64>> = match scope {
        ClientScope::Full => None,
        ClientScope::Restricted(hidden, stamp) => {
            if !stamp.matches(&vol) || vol.journal_refresh_in_progress {
                return Err(DISK_ANALYSIS_REFRESHING_ERROR.to_string());
            }
            Some(hidden)
        }
    };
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
mod tests;
