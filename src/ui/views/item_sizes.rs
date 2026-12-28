//! Size values shared by Details and Grid. Only visible items may request work.
use crate::app::folder_size_state::FolderSizeState;
use crate::app::live_file_size::{
    self, ActiveLiveFileSizeRequests, LiveFileSizeCache, LiveFileSizeRequest,
};
use crate::domain::file_entry::{is_path_inside_archive, FileEntry};
use crate::domain::grid_preferences::GridPreferences;
use crate::infrastructure::{folder_size_policy, windows::format_size};
use std::path::PathBuf;
use std::sync::mpsc::Sender;

pub(crate) struct ItemSizes<'a> {
    pub folders: &'a FolderSizeState,
    pub folder_requests: &'a mut Vec<PathBuf>,
    pub files: &'a mut LiveFileSizeCache,
    pub loading: &'a mut ActiveLiveFileSizeRequests,
    pub sender: &'a Sender<LiveFileSizeRequest>,
}

impl ItemSizes<'_> {
    pub fn cached(&self, item: &FileEntry) -> Option<u64> {
        if item.is_dir && !item.is_archive() {
            if !folder_size_policy::sizes_available(&item.path) {
                return None;
            }
            self.folders
                .display_size_cache
                .peek(&item.path)
                .map(|confirmed| confirmed.size)
                .or_else(|| self.folders.batch_progress.get(&item.path).copied())
                .or_else(|| self.folders.batch_cache.peek(&item.path).copied())
                .or_else(|| self.folders.size_sorting.sizes.get(&item.path).copied())
        } else {
            Some(
                live_file_size::cached_live_file_size(&item.path, item.modified, self.files)
                    .unwrap_or(item.size),
            )
        }
    }

    pub fn live_file(&mut self, item: &FileEntry) -> u64 {
        live_file_size::resolve_cached_or_enqueue_live_file_size(
            &item.path,
            item.modified,
            item.size,
            self.files,
            self.loading,
            self.sender,
        )
    }

    pub fn display(&mut self, item: &FileEntry, enqueue: bool) -> Option<u64> {
        if enqueue {
            if !item.is_dir || item.is_archive() {
                return Some(self.live_file(item));
            }
            // A display-only old value must never suppress a fresh request.
            if folder_size_policy::sizes_available(&item.path)
                && !self.folders.batch_cache.contains(&item.path)
                && !self.folders.size_sorting.has_current_size(&item.path)
                && !self.folders.batch_loading.contains(&item.path)
            {
                self.folder_requests.push(item.path.clone());
            }
        }
        self.cached(item)
    }

    pub fn grid_label(
        &mut self,
        item: &FileEntry,
        grid: GridPreferences,
        enqueue: bool,
    ) -> Option<String> {
        let folder = item.is_dir && !item.is_archive();
        let enabled = if folder {
            grid.show_folder_sizes
        } else {
            grid.show_file_sizes
        };
        if !enabled || item.drive_info.is_some() {
            return None;
        }
        // Virtual listings supply their own sizes. Shell archive entries have
        // no creation timestamp and cannot be probed as filesystem paths.
        if item.is_recycle_item() {
            return Some(format_size(item.size));
        }
        if item.created.is_none() && is_path_inside_archive(&item.path) {
            return (!folder || item.size > 0).then(|| format_size(item.size));
        }
        self.display(item, enqueue).map(format_size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sizes<'a>(
        folders: &'a FolderSizeState,
        pending: &'a mut Vec<PathBuf>,
        files: &'a mut LiveFileSizeCache,
        loading: &'a mut ActiveLiveFileSizeRequests,
        sender: &'a Sender<LiveFileSizeRequest>,
    ) -> ItemSizes<'a> {
        ItemSizes {
            folders,
            folder_requests: pending,
            files,
            loading,
            sender,
        }
    }

    #[test]
    fn grid_size_switches_are_independent_and_cache_only_reads_do_not_enqueue() {
        let folders = FolderSizeState::for_test();
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut pending = Vec::new();
        let mut files = LiveFileSizeCache::unbounded();
        let mut loading = ActiveLiveFileSizeRequests::default();
        let mut values = sizes(&folders, &mut pending, &mut files, &mut loading, &sender);
        let folder = FileEntry::from_path("folder".into(), true);
        let mut file = FileEntry::from_path("file.txt".into(), false);
        file.size = 4096;
        file.modified = 0;
        let mut grid = GridPreferences::default();
        assert!(values.grid_label(&folder, grid, true).is_none());
        assert!(values.grid_label(&file, grid, true).is_none());
        grid.show_folder_sizes = true;
        assert!(values.grid_label(&folder, grid, false).is_none());
        assert!(values.grid_label(&file, grid, true).is_none());
        assert!(values.folder_requests.is_empty());
        assert!(values.grid_label(&folder, grid, true).is_none());
        grid.show_folder_sizes = false;
        grid.show_file_sizes = true;
        assert!(values.grid_label(&folder, grid, true).is_none());
        assert_eq!(values.folder_requests, &[folder.path]);
        assert_eq!(
            values.grid_label(&file, grid, false),
            Some(format_size(4096))
        );
        assert!(receiver.try_recv().is_err());
        assert_eq!(
            values.grid_label(&file, grid, true),
            Some(format_size(4096))
        );
        assert_eq!(receiver.try_recv().unwrap().path, file.path);
        let archive = FileEntry::from_path("archive.zip".into(), true);
        assert_eq!(
            values.grid_label(&archive, grid, false),
            Some(format_size(archive.size))
        );
        let mut member = FileEntry::from_path("archive.zip/file.txt".into(), false);
        member.size = 256;
        assert_eq!(
            values.grid_label(&member, grid, true),
            Some(format_size(256))
        );
        let nested = FileEntry::from_path("archive.zip/folder".into(), true);
        grid.show_folder_sizes = true;
        assert!(values.grid_label(&nested, grid, true).is_none());
        assert_eq!(values.folder_requests.len(), 1);
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn grid_and_details_keep_display_sizes_while_refreshing_only_stale_folders() {
        let mut folders = FolderSizeState::for_test();
        let (sender, _receiver) = std::sync::mpsc::channel();
        let mut pending = Vec::new();
        let mut files = LiveFileSizeCache::unbounded();
        let mut loading = ActiveLiveFileSizeRequests::default();
        let folder = FileEntry::from_path("folder".into(), true);
        let grid = GridPreferences {
            show_folder_sizes: true,
            ..Default::default()
        };
        folders.cache_completed_folder_size(folder.path.clone(), 1234);
        for step in 0..4 {
            match step {
                1 => folders.invalidate_calculated_folder_size(&folder.path),
                2 => {
                    folders.batch_loading.insert(folder.path.clone());
                    folders.batch_progress.insert(folder.path.clone(), 25);
                }
                3 => {
                    folders.display_size_cache.pop(&folder.path);
                }
                _ => {}
            }
            pending.clear();
            let mut values = sizes(&folders, &mut pending, &mut files, &mut loading, &sender);
            let expected = if step == 3 { 25 } else { 1234 };
            assert_eq!(values.cached(&folder), Some(expected));
            assert_eq!(
                values.grid_label(&folder, grid, true),
                Some(format_size(expected))
            );
            assert_eq!(pending.len(), usize::from(step == 1));
        }
    }
}
