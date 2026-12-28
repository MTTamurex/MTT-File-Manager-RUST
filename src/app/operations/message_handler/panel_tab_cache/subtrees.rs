use super::super::dual_panel_events::probed_folder_key;
use super::super::watcher_reload::same_reload_folder;
use super::{invalidate_stored_listings, normalize_panel_path, tab_listing_path, ImageViewerApp};
use crate::app::dual_panel::ActivePanel;
use crate::infrastructure::directory_cache::DirectoryCache;
use crate::infrastructure::directory_dirty_registry::DirectoryDirtyRegistry;
use crate::infrastructure::directory_index::DirectoryIndex;
use crate::tabs::TabManager;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

// Capture the spellings used by tabs before deletion redirects their histories.
// A renamed folder may only be known through a descendant in the other pane.
fn retire_tabs(
    tabs: &mut TabManager,
    focused: ActivePanel,
    current: &str,
    inactive: Option<&str>,
    roots: &[PathBuf],
    key_for_path: fn(&Path) -> PathBuf,
) -> HashSet<PathBuf> {
    let keys: HashSet<_> = roots.iter().map(|path| key_for_path(path)).collect();
    let mut targets: HashSet<_> = roots.iter().cloned().collect();
    let mut affected = |path: &str| {
        if crate::domain::special_paths::is_virtual_path(path) {
            return false;
        }
        let path = tab_listing_path(path);
        let key = key_for_path(&path);
        let Some(depth) = key.ancestors().position(|dir| keys.contains(dir)) else {
            return false;
        };
        if depth == 0 {
            targets.insert(path.into_owned());
        } else if let Some(root) = path.ancestors().nth(depth) {
            targets.insert(root.to_owned());
        }
        true
    };
    affected(current);
    if let Some(inactive) = inactive {
        affected(inactive);
    }
    invalidate_stored_listings(tabs, inactive.is_some(), focused, affected);
    targets
}

fn retire_storage(
    registry: &DirectoryDirtyRegistry,
    cache: &DirectoryCache,
    index: Option<&Arc<DirectoryIndex>>,
    roots: &HashSet<PathBuf>,
) {
    // Remove/rename notifications need not report the entry type. Revoke
    // outstanding reads even for unlisted roots, without permanently tracking
    // a dirty directory for every file in a large delete batch.
    // Aliases in one batch can share a version. Check which roots were
    // already tracked before creating any temporary marker in this batch.
    let tracked: Vec<_> = roots
        .iter()
        .map(|root| registry.is_dirty(root) || cache.cached_at_ms(root).is_some())
        .collect();
    let mut temporary = Vec::new();
    for (root, tracked) in roots.iter().zip(tracked) {
        let version = registry.mark_dirty_recursive(root);
        if !tracked {
            temporary.push((root, version));
        }
        cache.invalidate_children(root);
    }
    if let Some(index) = index {
        if !index.invalidate_later(roots.iter().map(|root| (root.clone(), true)).collect()) {
            log::warn!("[DirectoryIndex] Could not queue subtree cleanup");
        }
    }
    for (root, version) in temporary {
        registry.clear_dirty_if_version(root, Some(version));
    }
}

impl ImageViewerApp {
    pub(in crate::app::operations::message_handler) fn invalidate_listing_subtrees(
        &mut self,
        roots: &[PathBuf],
    ) {
        self.invalidate_listing_subtrees_by(roots, normalize_panel_path);
    }

    pub(in crate::app::operations::message_handler) fn invalidate_probed_subtree(
        &mut self,
        root: &PathBuf,
    ) {
        self.invalidate_listing_subtrees_by(std::slice::from_ref(root), probed_folder_key);
        if let Some(parent) = root.parent().filter(|path| !path.as_os_str().is_empty()) {
            self.invalidate_listing_storage(parent, false);
            invalidate_stored_listings(
                &mut self.tab_manager,
                self.dual_panel_enabled,
                self.dual_panel_active,
                |view| same_reload_folder(Path::new(view), parent),
            );
        }
    }

    fn invalidate_listing_subtrees_by(
        &mut self,
        roots: &[PathBuf],
        key_for_path: fn(&Path) -> PathBuf,
    ) {
        if roots.is_empty() {
            return;
        }
        let roots = retire_tabs(
            &mut self.tab_manager,
            self.dual_panel_active,
            &self.navigation_state.current_path,
            self.dual_panel_inactive_state
                .as_ref()
                .filter(|_| self.dual_panel_enabled)
                .map(|snapshot| snapshot.path.as_str()),
            roots,
            key_for_path,
        );
        retire_storage(
            &self.directory_dirty_registry,
            &self.directory_cache,
            self.directory_index.as_ref(),
            &roots,
        );
        for root in &roots {
            self.miller_columns.invalidate(root);
            if let Some(snapshot) = self.dual_panel_inactive_state.as_mut() {
                snapshot.miller_columns.invalidate(root);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::{test_panel_snapshot as snapshot, DualPanelTabs};
    use std::sync::atomic::Ordering;

    #[test]
    fn probe_retires_saved_descendants_but_keeps_case_sibling_listings_and_selection() {
        use crate::domain::file_entry::{FileEntry, SyncStatus};

        let root = r"\\?\D:\Folder\A";
        let sibling = r"D:\Folder\a";
        let child = r"D:\Folder\a\Child";
        let items = Arc::new(vec![FileEntry {
            path: Path::new(child).join("file.txt"),
            name: "file.txt".into(),
            is_dir: false,
            size: 1,
            modified: 0,
            created: None,
            folder_cover: None,
            drive_info: None,
            sync_status: SyncStatus::None,
            is_hidden: false,
            recycle_bin: None,
        }]);
        let mut tabs = TabManager::new_at_path(root);
        let hidden = tabs.new_background_tab_at(child).unwrap();
        let saved = &mut tabs.tabs[hidden];
        saved.pinned = true;
        saved.items = items.clone();
        saved.selected_item = Some(0);
        saved.dual_panel_inactive_state = Some(snapshot(sibling));
        let mut panels = DualPanelTabs::new(snapshot(root), snapshot(sibling));
        let mut kept = snapshot(child);
        kept.items = items.clone();
        kept.selected_item = Some(0);
        let token = kept.folder_load_generation.clone();
        let generation = kept.generation;
        let index = panels.add_background_tab(ActivePanel::Left, kept).unwrap();
        panels.left.tabs[index].pinned = true;
        panels
            .add_background_tab(ActivePanel::Right, snapshot("d:/Folder/./A/Child"))
            .unwrap();
        tabs.active_mut().dual_panel_tabs = Some(panels);

        let targets = retire_tabs(
            &mut tabs,
            ActivePanel::Left,
            root,
            Some(sibling),
            &[root.into()],
            probed_folder_key,
        );
        assert!(targets.contains(Path::new(r"D:\Folder\A")));
        assert!(!targets.contains(Path::new(sibling)));
        let saved = &tabs.tabs[hidden];
        assert!(Arc::ptr_eq(&saved.items, &items));
        assert_eq!(saved.selected_item, Some(0));
        let other = saved.dual_panel_inactive_state.as_ref().unwrap();
        assert_eq!(other.loaded_path, sibling);
        let panels = tabs.active().dual_panel_tabs.as_ref().unwrap();
        assert!(panels.right.tabs[1].snapshot.loaded_path.is_empty());
        let kept = &panels.left.tabs[index].snapshot;
        assert!(Arc::ptr_eq(&kept.items, &items));
        assert_eq!(kept.selected_item, Some(0));
        assert_eq!(token.load(Ordering::Relaxed), generation);
    }

    #[test]
    fn drive_subtree_retires_the_loaded_root_but_not_a_drive_relative_tab() {
        let mut tabs = TabManager::new_at_path(r"C:\");
        let root = tabs.new_background_tab_at("D:").unwrap();
        let relative = tabs.new_background_tab_at("D:folder").unwrap();
        for index in [root, relative] {
            tabs.tabs[index].pending_items_rebuild = true;
        }
        let targets = retire_tabs(
            &mut tabs,
            ActivePanel::Left,
            r"C:\",
            None,
            &[PathBuf::from(r"\\?\D:\")],
            normalize_panel_path,
        );
        assert!(targets.contains(Path::new(r"D:\")));
        assert!(!targets.contains(Path::new("D:")));
        assert!(!tabs.tabs[root].pending_items_rebuild);
        assert!(tabs.tabs[relative].pending_items_rebuild);
    }

    #[test]
    fn closed_tab_memory_is_evicted_across_dos_and_unc_namespace_spellings() {
        let cache = DirectoryCache::new();
        let registry = DirectoryDirtyRegistry::new();
        for (root, child) in [
            (r"C:\Data\.\Folder", r"\\?\C:\Data\Folder\Nested"),
            (r"\\?\C:\Data\Folder", r"C:\Data\Folder\Nested"),
            (
                r"\\server\share\Folder",
                r"\\?\UNC\server\share\Folder\Nested",
            ),
            (
                r"\\?\UNC\server\share\Folder",
                r"\\server\share\Folder\Nested",
            ),
        ] {
            let child = PathBuf::from(child);
            cache.put(child.clone(), Vec::new());
            let scan = registry.observe(&child);
            retire_storage(
                &registry,
                &cache,
                None,
                &HashSet::from([PathBuf::from(root)]),
            );
            assert!(scan.changed());
            assert!(cache.get(&child).is_none());
        }
    }

    #[test]
    fn rename_retires_descendants_under_both_names_before_a_tab_switch() {
        let mut tabs = TabManager::new_at_path(r"C:\Data");
        let live = r"C:\Data\Old\Open";
        let hidden = r"\\?\C:\Data\Old\Nested";
        let mut panels = DualPanelTabs::new(snapshot(r"C:\Data"), snapshot(live));
        panels
            .add_background_tab(ActivePanel::Left, snapshot(hidden))
            .unwrap();
        panels
            .add_background_tab(ActivePanel::Right, snapshot(r"C:\Data\Old2\Nested"))
            .unwrap();
        let token = panels.left.tabs[1].snapshot.folder_load_generation.clone();
        let generation = token.load(Ordering::Relaxed);
        tabs.active_mut().dual_panel_tabs = Some(panels);
        let other = tabs.new_background_tab_at("c:/Data//./New/Nested").unwrap();
        tabs.tabs[other].total_items = 1;
        tabs.tabs[other].items_snapshot_compact = true;
        tabs.tabs[other].dual_panel_inactive_state = Some(snapshot(r"C:\Data\OLD\Child"));
        let roots = retire_tabs(
            &mut tabs,
            ActivePanel::Left,
            r"C:\Data",
            Some(live),
            &[PathBuf::from(r"C:\Data\Old"), PathBuf::from(r"C:\Data\New")],
            normalize_panel_path,
        );
        assert!(roots.contains(Path::new(r"\\?\C:\Data\Old")));
        assert!(roots.contains(Path::new(r"C:\Data\OLD")));
        assert_eq!(tabs.tabs[other].total_items, 0);
        assert!(!tabs.tabs[other].items_snapshot_compact);
        assert!(tabs.tabs[other]
            .dual_panel_inactive_state
            .as_ref()
            .unwrap()
            .loaded_path
            .is_empty());
        let panels = tabs.active().dual_panel_tabs.as_ref().unwrap();
        assert!(panels.left.tabs[1].snapshot.loaded_path.is_empty());
        assert_ne!(token.load(Ordering::Relaxed), generation);
        assert_eq!(panels.right.tabs[0].snapshot.loaded_path, live);
        assert_eq!(
            panels.right.tabs[1].snapshot.loaded_path,
            r"C:\Data\Old2\Nested"
        );
    }

    #[test]
    fn rename_cancels_both_scans_and_leaves_no_temporary_alias_marker() {
        let registry = DirectoryDirtyRegistry::new();
        let cache = DirectoryCache::new();
        let index = Arc::new(DirectoryIndex::open(Path::new(":memory:")).unwrap());
        let old = PathBuf::from(r"C:\Data\Old");
        let new = PathBuf::from(r"C:\Data\New");
        let roots = HashSet::from([old.clone(), new.clone(), PathBuf::from(r"\\?\C:\Data\Old")]);
        let paths = [old.join("Child"), new.join("Child")];
        let reads = paths.each_ref().map(|path| {
            index.put_directory(path, &[], 1).unwrap();
            cache.put(path.clone(), Vec::new());
            registry.observe(path)
        });
        retire_storage(&registry, &cache, Some(&index), &roots);
        assert!(registry.is_empty());
        for (path, read) in paths.iter().zip(reads) {
            assert!(read.changed());
            assert!(index.get_directory(path).is_none());
            assert!(!cache.put_if_current(path.clone(), Some(Vec::new()), || !read.changed()));
            assert!(cache.get(path).is_none());
        }
    }

    #[test]
    fn an_unlisted_removal_blocks_late_publication_after_the_marker_is_retired() {
        let registry = DirectoryDirtyRegistry::new();
        let cache = DirectoryCache::new();
        let index = Arc::new(DirectoryIndex::open(Path::new(":memory:")).unwrap());
        let root = PathBuf::from("c:/Data//./Old/");
        let child = PathBuf::from(r"C:\Data\Old\Nested");
        let sibling = PathBuf::from(r"C:\Data\Old2\Nested");
        for path in [&child, &sibling] {
            cache.put(path.clone(), Vec::new());
            index.put_directory(path, &[], 1).unwrap();
        }
        let read = registry.observe(&child);
        let other = registry.observe(&sibling);
        let mut roots = HashSet::from([root]);
        roots.extend((0..128).map(|n| PathBuf::from(format!(r"C:\Data\file-{n}.txt"))));
        retire_storage(&registry, &cache, Some(&index), &roots);
        assert!(registry.is_empty());
        assert!(read.changed());
        assert!(!other.changed());
        assert!(index.get_directory(&child).is_none());
        assert!(cache.get(&child).is_none());
        index.put_directory(&child, &[], 2).unwrap();
        assert!(!index.requires_rescan(&child));
        assert!(!cache.put_if_current(child.clone(), Some(Vec::new()), || !read.changed()));
        assert_eq!(index.get_directory(&child).unwrap().0.scan_duration_ms, 2);
        assert!(cache.get(&sibling).is_some());
        assert!(index.get_directory(&sibling).is_some());
    }
}
