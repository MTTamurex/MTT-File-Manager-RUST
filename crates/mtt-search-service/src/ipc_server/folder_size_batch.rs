//! A single request covers a bounded set of visible siblings. The caller
//! supplies the names; the response never discloses other directory entries.

mod probe;

use mtt_search_protocol::{FolderMeasurement, SearchResponse};
use windows::Win32::Foundation::HANDLE;

use crate::file_index::{ChildExclusions, IndexState, VolumeIndex};
use crate::volume_indices::{self, SharedVolumeIndices};
use crate::volume_lifecycle::VolumeLifecycle;

use super::folder_size_scope::FolderSizeScope;
use super::folder_size_snapshot::LookupStart;
use super::handler::{folder_size_needs_repair, sizes_not_loaded_error};
use super::pipe_io::send_response;

pub(super) fn handle(
    pipe: HANDLE,
    indices: &SharedVolumeIndices,
    lifecycle: &VolumeLifecycle,
    parent: &str,
    names: &[String],
) {
    // The protocol already validated the drive-rooted path and child names.
    let drive = char::from(parent.as_bytes()[0]).to_ascii_uppercase();
    let Some(_volume_use) = super::volume_access::acquire_one(pipe, lifecycle, drive) else {
        return;
    };
    if super::indexing_drives::reject_if_disabled(pipe, lifecycle, drive) {
        return;
    }
    let _operation = crate::memory_trim::begin_active_operation("folder size batch");
    let response = match query(pipe, indices, drive, parent, names) {
        Ok(slots) => SearchResponse::FolderSizeBatch(slots),
        Err(message) => SearchResponse::Error(message.into()),
    };
    let _ = send_response(pipe, &response);
}

fn ready(index: &VolumeIndex) -> Result<(), &'static str> {
    if !matches!(index.state, IndexState::Ready) {
        Err("Volume not ready")
    } else if !index.sizes_loaded {
        Err(sizes_not_loaded_error(index))
    } else if index.journal_refresh_in_progress {
        Err("Index refresh pending")
    } else {
        Ok(())
    }
}

fn query(
    pipe: HANDLE,
    indices: &SharedVolumeIndices,
    drive: char,
    parent: &str,
    names: &[String],
) -> Result<Vec<Option<FolderMeasurement>>, &'static str> {
    let handle = volume_indices::find_handle(indices, drive).ok_or("Volume not indexed")?;
    let (parent_frn, start) = {
        let index = handle.read();
        ready(&index)?;
        let frn = index
            .resolve_path_to_frn(parent)
            .ok_or("Path not found in index")?;
        (frn, LookupStart::capture(&index))
    };
    let scope = FolderSizeScope::new(pipe, &handle, drive, parent)?;
    let (directory, excluded) = match scope.open_batch_parent(parent_frn) {
        Err("Live path validation failed") => return Ok(vec![None; names.len()]),
        result => result?,
    };

    // Never hold an index lock during filesystem I/O or impersonation. An
    // inconclusive user probe goes through the existing two-context lookup.
    let probes = probe::inspect_all(&scope.client, directory, parent_frn, start.serial, names)?;

    let index = handle.read();
    start.check_scope(&index)?;
    let branches = excluded
        .as_ref()
        .filter(|hidden| !hidden.is_empty())
        .map(|hidden| hidden.by_child(&index, parent_frn));
    Ok(names
        .iter()
        .zip(probes)
        .map(|(name, live)| {
            let live = live?;
            if live.empty {
                start.check_empty(&index, live.frn).ok()?;
            }
            if excluded
                .as_ref()
                .is_some_and(|hidden| hidden.contains(&live.frn))
            {
                return None;
            }
            measure(&index, parent_frn, name, live, branches.as_deref())
        })
        .collect())
}

fn measure(
    index: &VolumeIndex,
    parent: u64,
    name: &str,
    live: probe::Directory,
    branches: Option<&ChildExclusions>,
) -> Option<FolderMeasurement> {
    // Look up the live reference directly, avoiding a sibling scan per path.
    let frn = live.frn;
    let record = index.records.get(&frn)?;
    if index.journal_refresh_in_progress
        || live.serial != index.volume_serial
        || !record.is_dir()
        || VolumeIndex::primary_parent(frn, record) != Some(parent)
        || index.names.try_get(record.name_ref()) != Some(name)
        || index.reparse_points.contains(&frn)
    {
        return None;
    }
    let (bytes, files, folders, zero) = if live.empty {
        (0, 0, 0, 0)
    } else if let Some(branches) = branches {
        index.child_summary(frn, branches)
    } else {
        crate::mft_reader::folder_size_for_service(index, frn)
    };
    // A new entry may already be visible on disk but not yet in the journal
    // reader's snapshot. Never publish an empty folder in that window.
    if !live.empty && files == 0 && folders == 0 {
        return None;
    }
    // Repair may need a write lock and live MFT reads. Return other results
    // immediately and let the single-folder request handle that case.
    if folder_size_needs_repair(bytes, files, zero, index.has_pending_size_refreshes()) {
        return None;
    }
    Some(FolderMeasurement {
        bytes,
        files,
        folders,
    })
}

#[cfg(test)]
mod tests;
