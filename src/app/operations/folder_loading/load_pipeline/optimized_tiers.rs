use super::{batches::Batches, Load};
use crate::infrastructure::ntfs_reader;
use crate::infrastructure::windows::directory_entry_filter::should_include_directory_entry;
use crate::infrastructure::windows::hdd_directory_reader::read_directory_hdd_batched;

pub(super) fn try_handle_optimized_tiers(load: &Load<'_>) -> bool {
    // Both native readers can block indefinitely on a cloud placeholder.
    // Even an HDD cache miss must use the timeout-protected reader.
    if load.view.cloud {
        return false;
    }
    // TIER 1: Try NTFS native API first (fastest for NTFS drives)
    if ntfs_reader::is_available() {
        log::debug!(
            "[FOLDER-LOADING] TIER 1: Trying NTFS native API (NtQueryDirectoryFile) for {:?}",
            load.path
        );
        if let Some(mut entries) = ntfs_reader::read_directory_fast(&load.path) {
            entries.retain(|entry| {
                load.active()
                    && should_include_directory_entry(
                        &entry.name,
                        entry.attributes,
                        load.job.show_hidden,
                    )
            });
            let mut batches = Batches::disk(load, Some(entries.len()));
            for dir_entry in entries {
                if !load.active() {
                    return true;
                }
                if !batches.push_disk_entry(
                    dir_entry.name,
                    dir_entry.attributes,
                    if dir_entry.is_dir { 0 } else { dir_entry.size },
                    dir_entry.modified,
                    Some(dir_entry.created).filter(|&c| c > 0),
                    false,
                ) {
                    return true;
                }
            }
            batches.finish();
            return true;
        }
    }

    // TIER 2: FindFirstFileExW has already filtered and batched the entries.
    if !load.active() {
        return true;
    }
    match read_directory_hdd_batched(&load.path, false, load.job.show_hidden) {
        Ok(chunks) => {
            let count = chunks.iter().map(Vec::len).sum();
            let mut batches = Batches::disk(load, Some(count));
            for chunk in chunks {
                if !batches.send(chunk) {
                    return true;
                }
            }
            batches.finish();
            true
        }
        Err(e) => {
            log::warn!("[FOLDER-LOADING] TIER 2 failed: {e}, falling back to standard Win32");
            false
        }
    }
}
