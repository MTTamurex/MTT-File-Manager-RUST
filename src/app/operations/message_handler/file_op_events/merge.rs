//! Existing directories need a listing refresh even if only an empty child was
//! created. They never authorize recursive tag or write-activity cleanup.
use super::{FileOperationResult, ImageViewerApp, WriteCompletion};
use crate::app::dual_panel::ActivePanel;
use crate::app::operations::folder_loading::tab_listing_path;
use crate::domain::file_tag::normalize_tag_path_key;
use crate::infrastructure::directory_cache::DirectoryCache;
use crate::infrastructure::directory_dirty_registry::DirectoryDirtyRegistry;
use crate::infrastructure::directory_index::DirectoryIndex;
use crate::tabs::TabManager;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[cfg(test)]
mod drive_root_tests;

pub(super) fn unpack(result: FileOperationResult) -> (FileOperationResult, Vec<PathBuf>) {
    match result {
        FileOperationResult::MergedTransfer {
            directories,
            completion,
        } => (*completion, directories),
        result => (result, Vec::new()),
    }
}

pub(super) struct MoveTargets {
    pub known_moved_pairs: Vec<(PathBuf, PathBuf)>,
    pub merged: Vec<PathBuf>,
    pub completed_at: WriteCompletion,
}

impl MoveTargets {
    /// Once tags have followed every confirmed pair, separate removed merge
    /// sources. Their existing targets keep their own previews and may contain
    /// unrelated writes. Only their listings changed.
    pub(super) fn separate_merged_directories(&mut self) {
        if self.merged.is_empty() {
            return;
        }
        let existing: HashSet<_> = self.merged.iter().collect();
        let removed: Vec<_> = self
            .known_moved_pairs
            .extract_if(.., |(_, target)| existing.contains(&*target))
            .map(|(source, _)| source)
            .collect();
        self.merged.extend(removed);
    }
}

/// Collect the exact spellings read by the loader, including case differences.
/// The shared panel cache invalidator retires the stored snapshots.
fn affected_tab_listings(
    tabs: &mut TabManager,
    focused: ActivePanel,
    folders: &mut Vec<PathBuf>,
    active: &str,
    inactive: Option<&str>,
    recursive: bool,
) -> (bool, bool) {
    let keys: HashSet<_> = folders
        .iter()
        .map(|p| PathBuf::from(normalize_tag_path_key(p)))
        .collect();
    let mut paths: HashSet<_> = folders.drain(..).collect();
    let mut collect = |view: &str| {
        let path = tab_listing_path(view);
        if paths.contains(path.as_ref()) {
            return true;
        }
        let key = normalize_tag_path_key(&path);
        let key = Path::new(&key);
        let affected = if recursive {
            key.ancestors().any(|part| keys.contains(part))
        } else {
            keys.contains(key)
        };
        if affected {
            paths.insert(path.into_owned());
        }
        affected
    };
    for tab in &tabs.tabs {
        collect(&tab.path);
    }
    super::super::panel_tab_cache::visit_cached_panel_tabs(
        tabs,
        inactive.is_some(),
        focused,
        |_| true,
        |snapshot| {
            collect(&snapshot.path);
        },
    );
    let panels = (collect(active), inactive.is_some_and(collect));
    folders.extend(paths);
    panels
}

fn invalidate_merged_listings(
    folders: &[PathBuf],
    dirty: &DirectoryDirtyRegistry,
    cache: &DirectoryCache,
    index: Option<&Arc<DirectoryIndex>>,
) {
    for folder in folders {
        dirty.mark_dirty(folder);
        cache.invalidate(folder);
    }
    if let Some(index) = index {
        if !index.invalidate_later(folders.iter().map(|path| (path.clone(), false)).collect()) {
            log::warn!("[DirectoryIndex] Could not queue transfer listing cleanup");
        }
    }
}

impl ImageViewerApp {
    /// Only a directory renamed as a unit changes the entire namespace under
    /// both roots. A merge leaves unreported descendant listings intact.
    pub(super) fn refresh_transfer_listings(&mut self, mut folders: Vec<PathBuf>, recursive: bool) {
        if folders.is_empty() {
            return;
        }
        let (active, inactive) = affected_tab_listings(
            &mut self.tab_manager,
            self.dual_panel_active,
            &mut folders,
            &self.navigation_state.current_path,
            self.dual_panel_inactive_state
                .as_ref()
                .filter(|_| self.dual_panel_enabled)
                .map(|panel| panel.path.as_str()),
            recursive,
        );
        for folder in &folders {
            self.sidebar_tree.clear_children(folder);
            self.invalidate_folder_size_cache(folder);
        }
        if recursive {
            self.invalidate_listing_subtrees(&folders);
        } else {
            self.invalidate_panel_tab_snapshots_for_paths(&folders);
            invalidate_merged_listings(
                &folders,
                &self.directory_dirty_registry,
                &self.directory_cache,
                self.directory_index.as_ref(),
            );
            for folder in &folders {
                self.invalidate_miller_column_caches(folder);
                if self.cache_manager.has_folder_preview_state(folder) {
                    self.invalidate_listed_folder_preview(folder);
                    self.schedule_folder_cover_refresh(folder);
                }
            }
            self.enqueue_disk_cache_invalidations(folders);
        }
        if active {
            self.loaded_path.clear();
            self.reload_current_folder_preserving_icon_cache();
        }
        if inactive {
            self.with_inactive_panel(|app| app.reload_folder_for_inactive());
        }
    }

    pub(super) fn refresh_merged_move(
        &mut self,
        mut merged: Vec<PathBuf>,
        source_folders: Vec<PathBuf>,
        mut moved_files: Vec<PathBuf>,
        moved_dests: Vec<PathBuf>,
    ) {
        moved_files.extend(moved_dests);
        self.invalidate_panel_tab_snapshots_for_paths(&moved_files);
        // CopyCompleted also refreshes the destination parent with zero copies.
        // Queue source cover discovery without reading the database on the UI.
        for folder in &source_folders {
            self.schedule_folder_cover_refresh(folder);
        }
        self.invalidate_content_ancestor_sizes(&source_folders);
        merged.extend(source_folders);
        self.refresh_transfer_listings(merged, false);
        self.rerun_search_view();
        self.watcher_cooldown_until = Some(Instant::now() + Duration::from_secs(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_merged_listings_are_invalidated_across_watcher_and_scan_prefixes() {
        for (reported, stored) in [
            (r"D:\target\tree", r"D:\target\tree"),
            (r"D:\target\tree", r"\\?\D:\target\tree"),
            (r"\\server\share\tree", r"\\?\UNC\server\share\tree"),
        ] {
            let target = PathBuf::from(stored);
            let child = target.join("nested");
            let other = target.with_file_name("tree-other");
            let cache = DirectoryCache::new();
            let dirty = DirectoryDirtyRegistry::new();
            let index = Arc::new(DirectoryIndex::open(Path::new(":memory:")).unwrap());
            let entries = [&target, &child, &other];
            for path in entries {
                cache.put(path.clone(), Vec::new());
                index.put_directory(path, &[], 0).unwrap();
                assert!(index.get_directory(path).is_some());
            }
            let observing_target = dirty.observe(&target);
            let observing_child = dirty.observe(&child);
            let mut folders = vec![PathBuf::from(reported)];
            let mut tabs = TabManager::new_at_path(r"D:\other");
            let reload = affected_tab_listings(
                &mut tabs,
                ActivePanel::Left,
                &mut folders,
                r"D:\other",
                None,
                false,
            );
            assert_eq!(reload, (false, false));
            invalidate_merged_listings(&folders, &dirty, &cache, Some(&index));
            assert!(dirty.is_dirty(&target));
            assert!(observing_target.changed());
            assert!(!observing_child.changed());
            for path in entries {
                let keep = path != &target;
                assert_eq!(cache.get(path).is_some(), keep);
                assert_eq!(index.get_directory(path).is_some(), keep);
            }
        }
    }

    #[test]
    fn atomic_move_finds_descendant_tabs_in_both_namespaces() {
        let mut tabs = TabManager::new_at_path(r"D:\other");
        tabs.new_background_tab_at(r"\\?\C:\Source\tree\child")
            .unwrap();
        tabs.new_background_tab_at(r"C:\source\tree2\child")
            .unwrap();
        let mut folders = vec![r"C:\source\tree".into(), r"D:\target\tree".into()];
        let reload = affected_tab_listings(
            &mut tabs,
            ActivePanel::Left,
            &mut folders,
            r"D:\other",
            Some(r"\\?\D:\target\Tree\child"),
            true,
        );
        assert_eq!(reload, (false, true));
        assert!(!folders.contains(&PathBuf::from(r"C:\source\tree2\child")));
        assert!(folders.contains(&PathBuf::from(r"\\?\C:\Source\tree\child")));
        assert!(folders.contains(&PathBuf::from(r"\\?\D:\target\Tree\child")));
    }

    #[test]
    fn only_prepared_listings_reload_on_either_panel_and_in_background_tabs() {
        let root = PathBuf::from(r"D:\target\tree");
        let nested = root.join("nested");
        let mut tabs = TabManager::new_at_path(r"D:\target\tree");
        tabs.new_background_tab_at("d:/target/TREE/nested/")
            .unwrap();
        let other = tabs.new_background_tab_at(r"D:\target\tree\other").unwrap();
        let alias = r"D:\Target\TREE\Nested";
        tabs.tabs[other].dual_panel_inactive_state = Some(crate::tabs::test_panel_snapshot(alias));
        let mut folders = vec![root.clone(), nested.clone()];
        let reload = affected_tab_listings(
            &mut tabs,
            ActivePanel::Left,
            &mut folders,
            r"\\?\D:\Target\Tree",
            Some(r"d:\target\tree\NESTED\"),
            false,
        );
        assert_eq!(reload, (true, true));
        assert!(folders.contains(&root) && folders.contains(&nested));
        assert!(folders.contains(&PathBuf::from(alias)));
        assert!(folders.contains(&PathBuf::from("d:/target/TREE/nested/")));
        assert!(!folders.contains(&root.join("other")));
        assert_eq!(
            affected_tab_listings(
                &mut tabs,
                ActivePanel::Left,
                &mut folders,
                r"D:\target\tree2",
                None,
                false,
            ),
            (false, false)
        );
    }

    #[test]
    fn moves_cover_new_directories_and_files_but_leave_other_merge_contents_alone() {
        use crate::infrastructure::windows::file_flags;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("tree");
        let nested = root.join("nested");
        let new = nested.join("new");
        let child = new.join("child.jpg");
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(&child, b"child").unwrap();
        let moved = nested.join("moved.jpg");
        let other = nested.join("other.jpg");
        std::fs::write(&moved, b"moved").unwrap();
        std::fs::write(&other, b"other").unwrap();
        let source = temp.path().join("source");
        let old = source.join("nested");
        let file_pair = (old.join("moved.jpg"), moved.clone());
        let directory_pair = (old.join("new"), new.clone());
        let mut targets = MoveTargets {
            known_moved_pairs: vec![
                file_pair.clone(),
                directory_pair.clone(),
                (old.clone(), nested.clone()),
                (source.clone(), root.clone()),
            ],
            merged: vec![root.clone(), nested.clone()],
            completed_at: WriteCompletion::now(),
        };
        let remap = crate::domain::auto_tag_rule::TagPathMoves::new(&targets.known_moved_pairs);
        assert_eq!(remap.remap(&old), Some(nested.clone()));
        assert_eq!(
            remap.remap(&old.join(r"new\child.jpg")),
            Some(child.clone())
        );
        assert_eq!(remap.remap(&other), None);
        targets.separate_merged_directories();
        assert_eq!(targets.known_moved_pairs, [file_pair, directory_pair]);
        assert_eq!(targets.merged, [root, nested, old, source]);
        let written: Vec<_> = targets
            .known_moved_pairs
            .into_iter()
            .map(|(_, path)| path)
            .collect();
        assert_eq!(written, [moved.clone(), new]);
        targets.completed_at.clear_write_activity(&written);
        assert!(file_flags::covers_completed_write(&moved));
        assert!(file_flags::covers_completed_write(&child));
        assert!(!file_flags::covers_completed_write(&other));
    }
}
