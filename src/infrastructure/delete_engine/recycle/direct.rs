//! Optional same-volume recycling that writes the Recycle Bin entry itself:
//! an index record plus a rename of the item into the per-user bin directory.
//!
//! This is an original implementation of the publicly documented index record
//! layout (see `index_record`). It runs only when enabled for the MTT engine,
//! after MTT's own confirmation, and returns every item it is not certain
//! about to Shell: other volume kinds, policies, missing bin directories,
//! unknown record versions, capacity limits, and every I/O failure.
mod commit;
mod index_record;
mod mounts;
mod notify;
mod owner;
mod policy;
mod volume;

pub(crate) use notify::{bin_changed, bin_icon_changed};

use mounts::MountedFolders;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use volume::{Volume, VolumeContext};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Direct {
    Recycled,
    /// Nothing changed; Shell must handle the item.
    UseShell,
    /// Nothing changed; the operation was cancelled.
    Cancelled,
}

/// One per deletion operation; shared by its parallel workers.
pub(crate) struct DirectRecycler {
    user_sid: Option<String>,
    /// Keyed by `X:\`.
    volumes: Mutex<HashMap<String, Volume>>,
    changed_bins: Mutex<HashSet<PathBuf>>,
    /// Set after a failed index lookup: an unavailable or slow index would
    /// otherwise make every later folder wait for its timeout. Folders are
    /// then measured by walking them.
    index_failed: AtomicBool,
    /// Listed on the first folder; `None` when the volumes cannot be listed.
    mounted_folders: OnceLock<Option<MountedFolders>>,
    /// Whether the files of a folder lie on its drive's own volume, by folder.
    file_volumes: Mutex<HashMap<PathBuf, bool>>,
}

impl DirectRecycler {
    pub(crate) fn new() -> Self {
        Self {
            user_sid: crate::infrastructure::windows::folder_access::process_user_sid(),
            volumes: Mutex::default(),
            changed_bins: Mutex::default(),
            index_failed: AtomicBool::new(false),
            mounted_folders: OnceLock::new(),
            file_volumes: Mutex::default(),
        }
    }

    pub(crate) fn try_recycle(
        &self,
        path: &Path,
        is_cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Direct {
        if is_cancelled() {
            return Direct::Cancelled;
        }
        let Some(user_sid) = self.user_sid.as_deref() else {
            return Direct::UseShell;
        };
        let Some(original) = index_record::original_path(path) else {
            return Direct::UseShell;
        };
        let original_path = PathBuf::from(OsString::from_wide(&original));
        let Some(root) = volume::drive_root(&original_path) else {
            return Direct::UseShell;
        };
        let source = verbatim(&original_path);
        let Ok((item, metadata)) = commit::open_source(&source) else {
            return Direct::UseShell;
        };
        let is_dir = metadata.is_dir();
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
            || !(is_dir || metadata.is_file())
            || !self.on_volume(&source, &root, is_dir)
        {
            return Direct::UseShell;
        }
        let size = if is_dir {
            let hosts_volume = self
                .mounted_folders
                .get_or_init(MountedFolders::load)
                .as_ref()
                .is_none_or(|mounts| mounts.any_inside(&original_path.to_string_lossy()));
            if hosts_volume {
                return Direct::UseShell;
            }
            match self.folder_size(&original_path, is_cancelled) {
                Some(total) => total,
                None if is_cancelled() => return Direct::Cancelled,
                None => return Direct::UseShell,
            }
        } else {
            metadata.len()
        };
        if is_cancelled() {
            return Direct::Cancelled;
        }
        let Some(bin) = self.reserve(&root, user_sid, size) else {
            return Direct::UseShell;
        };
        let record = index_record::encode(&original, size, index_record::FileTime::now());
        let result = commit::commit(&source, &item, &bin.directory, &record, is_cancelled);
        drop(item);
        match result {
            commit::Commit::Recycled => {
                self.finish(&root, size, true);
                notify::item_removed(&original_path, is_dir);
                lock(&self.changed_bins).insert(bin.path.clone());
                Direct::Recycled
            }
            commit::Commit::Cancelled => {
                self.finish(&root, size, false);
                Direct::Cancelled
            }
            commit::Commit::Failed => {
                self.finish(&root, size, false);
                if let Some(volume) = lock(&self.volumes).get_mut(&root) {
                    volume.invalidate();
                }
                Direct::UseShell
            }
        }
    }

    /// Whether `source` lies on `root`'s own volume. The system call walks
    /// the whole path and costs milliseconds per item. A file is never a
    /// mount point, so the answer for its folder holds for every file in it;
    /// a folder may itself host a volume, so each one is checked.
    fn on_volume(&self, source: &Path, root: &str, is_dir: bool) -> bool {
        let Some(folder) = source.parent().filter(|_| !is_dir) else {
            return volume::is_on_volume(source, root);
        };
        if let Some(&known) = lock(&self.file_volumes).get(folder) {
            return known;
        }
        let answer = volume::is_on_volume(source, root);
        lock(&self.file_volumes).insert(folder.to_path_buf(), answer);
        answer
    }

    /// From the MFT index while it answers, otherwise by walking the folder.
    fn folder_size(&self, path: &Path, is_cancelled: &(dyn Fn() -> bool + Sync)) -> Option<u64> {
        if !self.index_failed.load(Ordering::Relaxed) {
            match indexed_folder_size(path) {
                Some(total) => return Some(total),
                None => self.index_failed.store(true, Ordering::Relaxed),
            }
        }
        walked_folder_size(path, is_cancelled)
    }

    /// Shell may change bin occupancy and settings, or create a missing
    /// per-user bin directory: reload the facts of the volumes it handled
    /// before their next item.
    pub(crate) fn invalidate(&self, shell_paths: &[PathBuf]) {
        let roots: HashSet<String> = shell_paths
            .iter()
            .filter_map(|path| volume::drive_root(path))
            .collect();
        let mut volumes = lock(&self.volumes);
        for root in &roots {
            if let Some(volume) = volumes.get_mut(root) {
                volume.invalidate();
            }
        }
    }

    fn reserve(&self, root: &str, user_sid: &str, size: u64) -> Option<Arc<volume::Destination>> {
        lock(&self.volumes)
            .entry(root.to_string())
            .or_insert_with(Volume::new)
            .reserve(size, || VolumeContext::load(root, user_sid))
    }

    fn finish(&self, root: &str, size: u64, recycled: bool) {
        if let Some(volume) = lock(&self.volumes).get_mut(root) {
            volume.finish(size, recycled);
        }
    }
}

impl Drop for DirectRecycler {
    fn drop(&mut self) {
        let changed_bins = lock(&self.changed_bins);
        for bin_dir in changed_bins.iter() {
            notify::bin_changed(bin_dir);
        }
        if !changed_bins.is_empty() {
            notify::bin_icon_changed();
        }
    }
}

/// The search service serves only the installed app: tests use a stand-in.
#[cfg(not(test))]
fn indexed_folder_size(path: &Path) -> Option<u64> {
    crate::infrastructure::global_search::folder_size(path, || false)
        .ok()
        .map(|(total, _, _)| total)
}

#[cfg(test)]
use size_tests::indexed_folder_size;

/// Bytes under `path` on several threads, links not followed. `None` when
/// cancelled or when part of the tree cannot be listed: Shell then measures.
fn walked_folder_size(path: &Path, is_cancelled: &(dyn Fn() -> bool + Sync)) -> Option<u64> {
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let scan = crate::infrastructure::windows::folder_size::calculate_folder_size_parallel(
        path,
        &cancel,
        |_| {
            if is_cancelled() {
                cancel.store(true, Ordering::Relaxed);
            }
        },
    )?;
    (scan.inaccessible_dir_count == 0).then_some(scan.total_size)
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

/// Long-path safe form of a validated `X:\...` path.
fn verbatim(path: &Path) -> PathBuf {
    let mut value = OsString::from(r"\\?\");
    value.push(path.as_os_str());
    PathBuf::from(value)
}

#[cfg(test)]
mod size_tests;
#[cfg(test)]
mod tests;
