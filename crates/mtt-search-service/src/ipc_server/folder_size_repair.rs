//! Individual lookups can repair missing logical sizes after journal replay.
//! Keep the volume lock only for selecting candidates and applying the result.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::Instant;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
};

use super::folder_size_snapshot::{summary, LookupStart};
use super::handler::folder_size_needs_repair;
use crate::file_index::{directory_chain, VolumeIndex, FRN_MASK};
use crate::volume_indices::VolumeIndexHandle;

const REPAIR_LIMIT: usize = 4_096;
type Candidate = (u64, Option<String>);

pub(super) fn measure(
    handle: &VolumeIndexHandle,
    start: &LookupStart,
    dir: u64,
    excluded: Option<&HashSet<u64>>,
) -> Result<(u64, u64, u64, u64), &'static str> {
    measure_with(handle, start, dir, excluded, read_sizes)
}

fn measure_with(
    handle: &VolumeIndexHandle,
    start: &LookupStart,
    dir: u64,
    excluded: Option<&HashSet<u64>>,
    read: impl FnOnce(char, u32, Vec<Candidate>) -> Result<Vec<(u64, u64)>, String>,
) -> Result<(u64, u64, u64, u64), &'static str> {
    let (drive, usn, modified, candidates) = {
        let index = handle.read();
        start.check_scope(&index)?;
        let current = summary(&index, dir, excluded)?;
        let (bytes, files, _, zero) = current;
        if !folder_size_needs_repair(bytes, files, zero, index.has_pending_size_refreshes()) {
            return Ok(current);
        }
        let mut cache = HashMap::new();
        let candidates = index
            .zero_size_candidates(dir, excluded, REPAIR_LIMIT)
            .into_iter()
            .map(|frn| {
                let path = fallback_path(&index, frn, dir, excluded, &mut cache);
                (frn, path)
            })
            .collect();
        (
            index.drive_letter,
            index.last_usn,
            index.dir_modified_at.get(&dir).copied(),
            candidates,
        )
    };

    let updates = read(drive, start.serial, candidates).unwrap_or_else(|error| {
        eprintln!(
            "[FOLDER-SIZE] live size refresh failed: {}",
            crate::redact_paths(&error)
        );
        Vec::new()
    });
    if !updates.is_empty() {
        let mut index = handle.write();
        start.check_scope(&index)?;
        // A zero may now belong to another file in the same MFT slot, or
        // be a real truncation measured while the volume lock was released.
        if index.last_usn == usn && index.dir_modified_at.get(&dir).copied() == modified {
            let now = Instant::now();
            for (frn, size) in updates {
                index.repair_zero_size(frn, size, now);
            }
        } else if updates.iter().any(|(frn, _)| {
            index
                .records
                .get(frn)
                .is_some_and(|r| !r.is_dir() && r.size == 0)
        }) {
            // Conflicting measurements: retry this path without caching a
            // possible placeholder or pausing unrelated queries on the drive.
            return Err("Live path validation failed");
        }
        return summary(&index, dir, excluded);
    }
    // Another reader or the journal may have supplied the missing size.
    let index = handle.read();
    start.check_scope(&index)?;
    summary(&index, dir, excluded)
}

fn fallback_path(
    index: &VolumeIndex,
    frn: u64,
    dir: u64,
    excluded: Option<&HashSet<u64>>,
    cache: &mut HashMap<u64, String>,
) -> Option<String> {
    // A visible alias need not have its primary name in the visible tree.
    // In that case only the read by file reference is applicable.
    if index.hardlink_parents.contains_key(&frn) {
        let parent = VolumeIndex::primary_parent(frn, index.records.get(&frn)?)?;
        if !directory_chain(&index.records, parent)
            .take_while(|p| !excluded.is_some_and(|hidden| hidden.contains(p)))
            .any(|p| p == dir)
        {
            return None;
        }
    }
    crate::path_resolver::resolve_path_cached(frn, index, cache)
}

fn read_sizes(
    drive: char,
    serial: u32,
    candidates: Vec<Candidate>,
) -> Result<Vec<(u64, u64)>, String> {
    let volume = crate::usn_journal::open_volume(drive)?;
    // SAFETY: open_volume returns a newly owned CreateFileW handle.
    let _owner = unsafe { OwnedHandle::from_raw_handle(volume.0) };
    let record_size = crate::mft_reader::query_mft_geometry_pub(volume)?;
    let mut updates = Vec::new();
    for (frn, path) in candidates {
        let size = crate::mft_reader::read_single_file_size(volume, frn, record_size)
            .or_else(|| size_at_path(path?, frn, serial));
        if let Some(size) = size.filter(|&size| size != 0) {
            updates.push((frn, size));
        }
    }
    Ok(updates)
}

fn size_at_path(path: String, frn: u64, serial: u32) -> Option<u64> {
    let path = if path.starts_with(r"\\?\") {
        path
    } else {
        format!(r"\\?\{path}")
    };
    let file = File::options()
        .access_mode(FILE_READ_ATTRIBUTES.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns the handle until this synchronous call returns.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.ok()?;
    let id = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    if info.dwVolumeSerialNumber != serial
        || id & FRN_MASK != frn
        || info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0
    {
        return None;
    }
    Some((u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow))
}

#[cfg(test)]
mod tests;
