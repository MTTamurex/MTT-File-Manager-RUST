use super::{batches::Batches, Load};
use crate::domain::file_entry::{is_archive_extension, FileEntry, SyncStatus};
use crate::infrastructure::directory_index::IndexedFile;
use crate::infrastructure::onedrive;
use crate::infrastructure::windows::{is_shell_navigation_path, list_shell_folder};
use std::path::Path;

fn directory_mtime_ms(path: &Path) -> Option<u64> {
    std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as u64)
}

// Changes inside a subfolder update its mtime without touching the parent.
// For an index hit, build paths only for this sample before committing to it.
fn any_subfolder_mtime_stale<P: AsRef<Path>>(folders: impl Iterator<Item = (P, u64)>) -> bool {
    const MAX_SUBFOLDER_MTIME_CHECKS: usize = 20;
    folders
        .take(MAX_SUBFOLDER_MTIME_CHECKS)
        .any(|(path, modified)| {
            directory_mtime_ms(path.as_ref()).map(|ms| ms / 1_000) != Some(modified)
        })
}

fn try_memory(load: &Load<'_>, prefer_reliable_scan: &mut bool) -> bool {
    if *prefer_reliable_scan {
        return false;
    }
    let Some((entries, cached_at_ms, revision)) = load.read_memory() else {
        return false;
    };
    let stale = if load.view.cloud {
        // Metadata calls can block on cloud-only folders.
        let expired = !onedrive::directory_cache_is_recent(cached_at_ms);
        *prefer_reliable_scan |= expired;
        expired
    } else if let Some(modified) = directory_mtime_ms(&load.path) {
        modified > cached_at_ms
            || any_subfolder_mtime_stale(
                entries
                    .iter()
                    .filter(|e| e.is_dir)
                    .map(|e| (&e.path, e.modified)),
            )
    } else {
        *prefer_reliable_scan = true;
        true
    };
    if stale {
        load.invalidate_stale(revision, true);
        return false;
    }
    if !load.can_replay(revision) {
        return false;
    }
    log::debug!(
        "[FOLDER-LOADING] DirectoryCache hit: {} entries",
        entries.len()
    );
    Batches::cached(load, &entries);
    true
}

fn try_index(load: &Load<'_>, prefer_reliable_scan: &mut bool) -> bool {
    let Some((meta, files, revision)) = load.read_index() else {
        return false;
    };
    let Some(modified) = directory_mtime_ms(&load.path) else {
        *prefer_reliable_scan = true;
        load.invalidate_stale(revision, false);
        return false;
    };
    if modified / 1_000 > meta.last_scan
        || any_subfolder_mtime_stale(
            files
                .iter()
                .filter(|f| f.is_dir || is_archive_extension(&f.name))
                .map(|f| (load.path.join(&f.name), f.modified)),
        )
    {
        load.invalidate_stale(revision, false);
        return false;
    }
    if !load.can_replay(revision) {
        return false;
    }
    send_indexed(load, files, revision);
    true
}

pub(super) fn send_indexed(load: &Load<'_>, files: Vec<IndexedFile>, revision: usize) {
    let mut batches = Batches::indexed(load, files.len(), revision);
    for file in files {
        if !load.active() {
            return;
        }
        let is_archive = is_archive_extension(&file.name);
        let entry = FileEntry {
            path: load.path.join(&file.name),
            name: file.name,
            is_dir: file.is_dir || is_archive,
            size: if file.is_dir && !is_archive {
                0
            } else {
                file.size
            },
            modified: file.modified,
            created: Some(file.created).filter(|&c| c > 0),
            folder_cover: None,
            drive_info: None,
            sync_status: SyncStatus::None,
            is_hidden: false,
            recycle_bin: None,
        };
        if !batches.push(entry) {
            return;
        }
    }
    batches.finish();
}

pub(super) fn try_handle_fast_paths(load: &Load<'_>, prefer_reliable_scan: &mut bool) -> bool {
    let job = load.job;
    if !job.force_refresh && try_memory(load, prefer_reliable_scan) {
        return true;
    }
    if !load.active() {
        return true;
    }
    if is_shell_navigation_path(&load.path, false) {
        match list_shell_folder(&load.path) {
            Ok(items) => {
                if load.active() && !items.is_empty() {
                    let _ = job.file_entry_sender.send((job.my_gen, items));
                }
                load.complete();
                return true;
            }
            Err(e) => log::error!("[FOLDER-LOADING] Shell folder listing failed: {e:?}"),
        }
    }
    if job.force_refresh || *prefer_reliable_scan || !load.can_reuse_listing() {
        return false;
    }
    if try_index(load, prefer_reliable_scan) {
        return true;
    }
    // A prefetch or the other panel may have finished during validation.
    try_memory(load, prefer_reliable_scan)
}
