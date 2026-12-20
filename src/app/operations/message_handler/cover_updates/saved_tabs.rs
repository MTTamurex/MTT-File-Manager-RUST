use super::super::panel_tab_cache::visit_cached_panel_tabs;
use super::CoverUpdate;
use crate::app::dual_panel::ActivePanel;
use crate::tabs::TabManager;
use std::path::Path;

impl CoverUpdate<'_> {
    /// Restoring an inactive tab can reuse its rows without another listing.
    /// Tag views and recursive searches can contain folders from many parents.
    fn concerns_listing(&self, path: &str) -> bool {
        if crate::domain::special_paths::is_tag_view_path(path) {
            return true;
        }
        let base = crate::domain::special_paths::search_base_from_view_path(path);
        let includes = |folder: &Path| {
            base.map_or_else(
                || folder.parent() == Some(Path::new(path)),
                |root| folder.starts_with(root),
            )
        };
        match self {
            Self::Resolved(covers) => covers.keys().any(|folder| includes(folder)),
            Self::Invalidated(folder) => includes(folder),
            Self::Missing(files) => files.iter().filter_map(|file| file.parent()).any(includes),
        }
    }

    pub(super) fn apply_to_saved_tabs(
        &self,
        tabs: &mut TabManager,
        dual_panel_enabled: bool,
        focused_panel: ActivePanel,
    ) {
        // Only live rows may trigger a replacement upload. A stale hint in
        // storage must not cancel the correct job in the visible panel.
        for (index, tab) in tabs.tabs.iter_mut().enumerate() {
            if index != tabs.active_tab && self.concerns_listing(&tab.path) {
                self.apply_to_panel(
                    &mut tab.all_items,
                    (!tab.items_snapshot_compact).then_some(&mut tab.items),
                    &mut tab.selected_file,
                    &mut tab.items_revision,
                    &mut |_| {},
                );
            }
        }
        visit_cached_panel_tabs(
            tabs,
            dual_panel_enabled,
            focused_panel,
            |path| self.concerns_listing(path),
            |panel| {
                self.apply_to_panel(
                    &mut panel.all_items,
                    (!panel.items_snapshot_compact).then_some(&mut panel.items),
                    &mut panel.selected_file,
                    &mut panel.items_revision,
                    &mut |_| {},
                );
            },
        );
    }
}

#[test]
fn folder_preview_saved_tabs_restore_the_latest_hint_and_selection() {
    use crate::domain::file_entry::FileEntry;
    use crate::tabs::TabState;
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    let branch = dir.path().join("branch");
    let parent = branch.to_str().unwrap();
    let folder = branch.join("folder");
    let mut item = FileEntry::from_path(folder.clone(), true);
    item.folder_cover = Some(folder.join("first.jpg"));
    let second = folder.join("second.jpg");
    let rows = Arc::new(vec![item.clone()]);
    let mut tabs = TabManager::new_at_path(parent);
    let search = crate::domain::special_paths::search_view_path(1, dir.path().to_str().unwrap());
    for (location, compact) in [(parent, true), (parent, false), (search.as_str(), true)] {
        let mut tab = TabState::new_at_path(tabs.tabs.len(), location);
        tab.all_items = rows.clone();
        tab.items_snapshot_compact = compact;
        if !compact {
            tab.items = rows.clone();
        }
        tab.selected_file = Some(item.clone());
        tabs.tabs.push(tab);
    }
    let updates = HashMap::from([(folder.clone(), Some(second.clone()))]);
    let missing = HashSet::from([second.clone()]);
    for (update, expected) in [
        (CoverUpdate::Resolved(&updates), Some(second)),
        (CoverUpdate::Missing(&missing), None),
    ] {
        update.apply_to_saved_tabs(&mut tabs, false, ActivePanel::Left);
        for tab in &tabs.tabs[1..] {
            assert_eq!(tab.restore_items_snapshot()[0].folder_cover, expected);
            assert_eq!(tab.selected_file.as_ref().unwrap().folder_cover, expected);
            assert_eq!(tab.items.is_empty(), tab.items_snapshot_compact);
        }
        assert_eq!(rows[0].folder_cover, item.folder_cover);
    }
}
