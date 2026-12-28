use super::{affected_tab_listings, invalidate_merged_listings};
use crate::app::dual_panel::ActivePanel;
use crate::infrastructure::directory_cache::DirectoryCache;
use crate::infrastructure::directory_dirty_registry::DirectoryDirtyRegistry;
use crate::tabs::{test_panel_snapshot as snapshot, DualPanelTabs, TabManager};
use std::path::{Path, PathBuf};

#[test]
fn merged_move_reloads_both_source_panes_and_invalidates_only_the_root_key() {
    let root = Path::new(r"D:\");
    let short = Path::new("D:");
    let target = Path::new(r"E:\target\tree");
    for view in ["D:", r"D:\"] {
        let mut tabs = TabManager::new_at_path(view);
        let mut folders = vec![target.to_owned(), root.to_owned()];
        let reload = affected_tab_listings(
            &mut tabs,
            ActivePanel::Left,
            &mut folders,
            view,
            Some(view),
            false,
        );
        assert_eq!(reload, (true, true));
        assert_eq!(folders.len(), 2);
        assert!(folders.iter().any(|p| p == root));
        assert!(folders.iter().any(|p| p == target));

        let cache = DirectoryCache::new();
        let registry = DirectoryDirtyRegistry::new();
        cache.put(short.to_owned(), Vec::new());
        cache.put(root.to_owned(), Vec::new());
        invalidate_merged_listings(&folders, &registry, &cache, None);
        assert!(registry.is_dirty(root) && cache.get(root).is_none());
        assert!(!registry.is_dirty(short) && cache.get(short).is_some());
    }
}

#[test]
fn merged_listings_collect_stored_drive_roots_without_expanding_events_or_relative_views() {
    let mut tabs = TabManager::new_at_path(r"C:\");
    tabs.new_background_tab_at("D:").unwrap();
    let mut panels = DualPanelTabs::new(snapshot(r"C:\"), snapshot(r"F:\"));
    panels
        .add_background_tab(ActivePanel::Right, snapshot("E:"))
        .unwrap();
    tabs.active_mut().dual_panel_tabs = Some(panels);
    let mut folders = vec![PathBuf::from(r"\\?\D:\"), PathBuf::from(r"\\?\E:\")];
    let reload = affected_tab_listings(
        &mut tabs,
        ActivePanel::Left,
        &mut folders,
        "D:folder",
        Some("E:folder"),
        false,
    );
    assert_eq!(reload, (false, false));
    for root in [r"D:\", r"E:\"] {
        assert!(folders.iter().any(|p| p == Path::new(root)));
    }
    assert_eq!(folders.len(), 4);

    let mut events = vec![PathBuf::from("D:")];
    assert_eq!(
        affected_tab_listings(
            &mut tabs,
            ActivePanel::Left,
            &mut events,
            "D:",
            Some(r"D:\"),
            false,
        ),
        (false, false)
    );
    assert_eq!(events, [PathBuf::from("D:")]);
}
