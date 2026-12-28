use super::{invalidate_stored_listings, normalize_panel_path, tab_listing_key, tab_listing_path};
use crate::app::dual_panel::ActivePanel;
use crate::app::state::ImageViewerApp;
use crate::infrastructure::directory_cache::DirectoryCache;
use crate::infrastructure::directory_dirty_registry::DirectoryDirtyRegistry;
use crate::infrastructure::directory_index::DirectoryIndex;
use crate::tabs::TabManager;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn invalidate_tabs(
    tabs: &mut TabManager,
    dual_panel_enabled: bool,
    focused: ActivePanel,
    current: &str,
    inactive: Option<&str>,
    paths: &[impl AsRef<Path>],
) -> HashSet<PathBuf> {
    let mut aliases = HashSet::new();
    let Some((first, rest)) = paths.split_first() else {
        return aliases;
    };
    // The usual single-folder notification needs no lookup table.
    let first = first.as_ref();
    let first_key = normalize_panel_path(first);
    let other_keys: HashSet<_> = rest
        .iter()
        .map(|path| normalize_panel_path(path.as_ref()))
        .collect();
    let mut affected = |view: &str| {
        let key = tab_listing_key(view);
        if key != first_key && !other_keys.contains(&key) {
            return false;
        }
        let listing = tab_listing_path(view);
        if listing.as_ref() != first {
            aliases.insert(listing.into_owned());
        }
        true
    };

    // The stored-tab visitor protects live snapshots. Their actual navigation
    // paths can differ from the last copies saved in the tab manager.
    affected(current);
    if let Some(view) = inactive.filter(|_| dual_panel_enabled) {
        affected(view);
    }
    invalidate_stored_listings(tabs, dual_panel_enabled, focused, affected);
    aliases
}

fn invalidate_storage(
    registry: &DirectoryDirtyRegistry,
    cache: &DirectoryCache,
    index: Option<&Arc<DirectoryIndex>>,
    paths: &[impl AsRef<Path>],
    mut aliases: HashSet<PathBuf>,
) {
    // The original change revokes observations across case variants. Only
    // its own spelling needs a version for a future reader to acknowledge.
    for path in paths {
        let path = path.as_ref();
        registry.mark_dirty(path);
        cache.invalidate(path);
        // Another parent in the batch may already supply this spelling.
        aliases.remove(path);
    }
    for alias in &aliases {
        cache.invalidate(alias);
    }
    if let Some(index) = index {
        let originals = paths.iter().map(|path| path.as_ref().to_owned());
        let batch = originals.chain(aliases).map(|path| (path, false)).collect();
        if !index.invalidate_later(batch) {
            log::warn!("[DirectoryIndex] Could not queue listing cleanup");
        }
    }
}

impl ImageViewerApp {
    pub(in crate::app::operations::message_handler) fn invalidate_changed_listings(
        &mut self,
        paths: &[impl AsRef<Path>],
    ) {
        let aliases = invalidate_tabs(
            &mut self.tab_manager,
            self.dual_panel_enabled,
            self.dual_panel_active,
            &self.navigation_state.current_path,
            self.dual_panel_inactive_state
                .as_ref()
                .map(|panel| panel.path.as_str()),
            paths,
        );
        invalidate_storage(
            &self.directory_dirty_registry,
            &self.directory_cache,
            self.directory_index.as_ref(),
            paths,
            aliases,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tabs::{test_panel_snapshot as snapshot, DualPanelTabs};

    #[test]
    fn rename_acknowledgement_cannot_restore_saved_listings_under_other_spellings() {
        let event = Path::new(r"C:\Folder");
        let outer = r"C:\FOLDER";
        let inner = r"\\?\C:\folder";
        let other_pane = r"C:\FoLder";
        let sibling = r"C:\Folder2";
        let child = r"C:\Folder\Child";
        let mut tabs = TabManager::new_at_path(sibling);
        let saved = tabs.new_background_tab_at(outer).unwrap();
        tabs.tabs[saved].total_items = 1;
        tabs.tabs[saved].items_snapshot_compact = true;
        tabs.tabs[saved].dual_panel_inactive_state = Some(snapshot(other_pane));
        let unrelated = tabs.new_background_tab_at(sibling).unwrap();
        tabs.tabs[unrelated].total_items = 1;
        let mut panels = DualPanelTabs::new(snapshot(sibling), snapshot(child));
        panels
            .add_background_tab(ActivePanel::Left, snapshot(inner))
            .unwrap();
        panels
            .add_background_tab(ActivePanel::Right, snapshot(outer))
            .unwrap();
        tabs.active_mut().dual_panel_tabs = Some(panels);

        let registry = DirectoryDirtyRegistry::new();
        let cache = DirectoryCache::new();
        let index = Arc::new(DirectoryIndex::open(Path::new(":memory:")).unwrap());
        let changed = [
            event,
            Path::new(outer),
            Path::new(inner),
            Path::new(other_pane),
        ];
        let kept = [Path::new(sibling), Path::new(child)];
        for path in changed.into_iter().chain(kept) {
            cache.put(path.to_owned(), Vec::new());
            index.put_directory(path, &[], 1).unwrap();
            assert!(cache.get(path).is_some() && index.get_directory(path).is_some());
        }
        let old = registry.observe(Path::new(outer));
        let unaffected = registry.observe(Path::new(child));
        let aliases = invalidate_tabs(
            &mut tabs,
            true,
            ActivePanel::Left,
            sibling,
            Some(child),
            &[event],
        );
        assert_eq!(aliases.len(), 3);
        invalidate_storage(&registry, &cache, Some(&index), &[event], aliases);
        assert!(old.changed() && !unaffected.changed());
        let reader = registry.observe(event);
        assert!(registry.clear_dirty_if_version(event, reader.version()));
        assert!(registry.is_empty() && !reader.changed());
        let panels = tabs.active().dual_panel_tabs.as_ref().unwrap();
        for panel in [&panels.left, &panels.right] {
            assert!(panel.tabs[1].snapshot.loaded_path.is_empty());
        }
        assert_eq!(tabs.tabs[unrelated].total_items, 1);
        tabs.switch_to(saved);
        let tab = tabs.active();
        assert_eq!(tab.total_items, 0);
        assert!(!tab.items_snapshot_compact);
        assert!(tab
            .dual_panel_inactive_state
            .as_ref()
            .unwrap()
            .loaded_path
            .is_empty());
        for path in changed {
            assert!(!registry.observe(path).was_dirty());
            assert!(cache.get(path).is_none() && index.get_directory(path).is_none());
        }
        for path in kept {
            assert!(cache.get(path).is_some() && index.get_directory(path).is_some());
        }

        let path = Path::new(outer);
        let fresh = registry.observe(path);
        index.put_directory(path, &[], 2).unwrap();
        assert!(!index.requires_rescan(path));
        assert!(cache.put_if_current(path.to_owned(), Some(Vec::new()), || !fresh.changed()));
        assert!(!cache.put_if_current(path.to_owned(), None, || !old.changed()));
        assert!(cache.get(path).is_some());
        assert_eq!(index.get_directory(path).unwrap().0.scan_duration_ms, 2);
    }

    #[test]
    fn delete_batch_evicts_both_live_spellings_before_the_first_panel_acknowledges() {
        let event = r"C:\Folder";
        let alternate = r"C:\FOLDER";
        let saved = r"D:\folder";
        let parents = [PathBuf::from(event), PathBuf::from(r"D:\Folder")];
        for (current, inactive) in [(alternate, event), (event, alternate)] {
            let mut tabs = TabManager::new_at_path(current);
            let mut panels = DualPanelTabs::new(snapshot(current), snapshot(inactive));
            panels.left.tabs[0].snapshot.selected_item = Some(0);
            tabs.active_mut().dual_panel_tabs = Some(panels);
            let other = tabs.new_background_tab_at(saved).unwrap();
            tabs.tabs[other].pending_items_rebuild = true;
            let registry = DirectoryDirtyRegistry::new();
            let previous = registry.mark_dirty(Path::new(saved));
            let cache = DirectoryCache::new();
            let index = Arc::new(DirectoryIndex::open(Path::new(":memory:")).unwrap());
            let paths = [Path::new(alternate), Path::new(saved)];
            for path in paths {
                cache.put(path.to_owned(), Vec::new());
                index.put_directory(path, &[], 1).unwrap();
            }
            let aliases = invalidate_tabs(
                &mut tabs,
                true,
                ActivePanel::Left,
                current,
                Some(inactive),
                &parents,
            );
            invalidate_storage(&registry, &cache, Some(&index), &parents, aliases);
            let first = registry.observe(&parents[0]);
            assert!(registry.clear_dirty_if_version(&parents[0], first.version()));
            let next = registry.observe(Path::new(alternate));
            assert!(!first.changed() && !next.was_dirty());
            assert_eq!(registry.version(Path::new(saved)), Some(previous));
            assert!(registry.is_dirty(&parents[1]));
            for path in paths {
                assert!(cache.get(path).is_none() && index.get_directory(path).is_none());
            }
            assert!(!tabs.tabs[other].pending_items_rebuild);
            let panels = tabs.active().dual_panel_tabs.as_ref().unwrap();
            assert_eq!(panels.left.tabs[0].snapshot.loaded_path, current);
            assert_eq!(panels.left.tabs[0].snapshot.selected_item, Some(0));
            assert_eq!(panels.right.tabs[0].snapshot.loaded_path, inactive);
        }
    }

    #[test]
    fn only_navigation_expands_a_bare_drive_to_the_loaded_root() {
        let mut tabs = TabManager::new_at_path(r"C:\");
        let saved = tabs.new_background_tab_at("D:").unwrap();
        tabs.tabs[saved].total_items = 1;
        let relative = Path::new("D:");
        let root = Path::new(r"D:\");
        let registry = DirectoryDirtyRegistry::new();
        let cache = DirectoryCache::new();
        cache.put(root.to_owned(), Vec::new());
        let aliases = invalidate_tabs(
            &mut tabs,
            false,
            ActivePanel::Left,
            r"C:\",
            None,
            &[relative],
        );
        assert!(aliases.is_empty());
        invalidate_storage(&registry, &cache, None, &[relative], aliases);
        assert!(cache.get(root).is_some() && !registry.is_dirty(root));
        assert_eq!(tabs.tabs[saved].total_items, 1);

        let event = Path::new(r"\\?\D:\");
        let version = registry.version(relative);
        cache.put(relative.to_owned(), Vec::new());
        let aliases = invalidate_tabs(&mut tabs, false, ActivePanel::Left, r"C:\", None, &[event]);
        assert_eq!(aliases, HashSet::from([root.to_owned()]));
        invalidate_storage(&registry, &cache, None, &[event], aliases);
        assert_eq!(tabs.tabs[saved].total_items, 0);
        assert!(cache.get(root).is_none() && registry.is_dirty(root));
        assert!(cache.get(relative).is_some());
        assert_eq!(registry.version(relative), version);
    }
}
