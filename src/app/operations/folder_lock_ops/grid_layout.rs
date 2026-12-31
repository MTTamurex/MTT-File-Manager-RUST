use super::{resolve_folder_lock, FolderLock, ImageViewerApp};
use crate::domain::file_entry::ViewMode;
use crate::domain::grid_preferences::{GridPreferences, ThumbnailLayout};

fn for_visit(
    mut grid: GridPreferences,
    temporary: Option<ThumbnailLayout>,
    lock: Option<&FolderLock>,
) -> GridPreferences {
    if let Some(layout) = lock.map_or(temporary, |lock| lock.grid_layout) {
        grid.layout = layout;
    }
    grid
}

impl ImageViewerApp {
    pub(crate) fn effective_grid_preferences(&self) -> GridPreferences {
        // A restored inactive pane can render before focus refreshes its lock flag.
        let lock = if self.current_folder_locked
            || (self.in_inactive_panel_context && !self.folder_locks.is_empty())
        {
            resolve_folder_lock(&self.folder_locks, &self.navigation_state.current_path)
                .map(|(_, lock)| lock)
        } else {
            self.editable_folder_view()
        };
        for_visit(
            self.explorer_preferences.grid,
            self.temporary_grid_layout,
            lock,
        )
    }

    pub(super) fn current_grid_layout(&self) -> Option<ThumbnailLayout> {
        (self.view_mode == ViewMode::Grid && !self.navigation_state.is_computer_view)
            .then(|| self.effective_grid_preferences().layout)
    }

    /// A gallery's saved pixel offset can describe different rows on return.
    pub(in crate::app::operations) fn reveal_restored_gallery_selection(&mut self) {
        if self.selected_item.is_some()
            && self.current_grid_layout() == Some(ThumbnailLayout::Gallery)
        {
            self.scroll_to_selected = true;
        }
    }

    pub(crate) fn choose_grid_layout(&mut self, layout: ThumbnailLayout) {
        if self.current_folder_locked || self.navigation_state.is_computer_view {
            return;
        }
        let local = self.editable_folder_view().is_some();
        self.temporary_grid_layout =
            (local || layout != self.explorer_preferences.grid.layout).then_some(layout);
        if self.view_mode != ViewMode::Grid {
            self.change_view_mode(ViewMode::Grid);
        } else if local {
            self.save_view_change(|_| {});
        }
        self.ui_ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::file_entry::{FoldersPosition, GroupMode, SortMode};
    use crate::domain::folder_lock::{FolderLockScope, FolderLocks};
    use crate::domain::grid_preferences::MediaBadge;
    use crate::infrastructure::app_state_db::AppStateDb;

    #[test]
    fn a_saved_layout_overrides_only_the_layout_and_obeys_lock_scope() {
        let db = AppStateDb::new_in_memory().unwrap();
        let default = GridPreferences {
            layout: ThumbnailLayout::Compact,
            media_badge: MediaBadge::Icon,
            show_folder_sizes: true,
            ..Default::default()
        };
        let chosen = for_visit(default, Some(ThumbnailLayout::Gallery), None);
        assert_eq!(chosen.layout, ThumbnailLayout::Gallery);
        assert_eq!(for_visit(default, None, None), default);
        let lock = FolderLock {
            view_mode: ViewMode::Grid,
            grid_layout: Some(chosen.layout),
            sort_mode: SortMode::Date,
            sort_descending: true,
            folders_position: FoldersPosition::Last,
            group_mode: GroupMode::Type,
            group_descending: false,
            scope: FolderLockScope::Descendants,
        };
        let parent = r"C:\Folder";
        let child = r"C:\Folder\Child";
        db.save_folder_lock(parent, &lock).unwrap();
        let restored = |path: &str| {
            let locks = db.get_all_folder_locks();
            let lock = resolve_folder_lock(&locks, path).map(|(_, lock)| lock);
            for_visit(default, None, lock)
        };
        assert_eq!(restored(parent), chosen);
        assert_eq!(restored(child), chosen);
        assert_eq!(restored(r"D:\"), default);

        let mut local = lock.clone();
        local.scope = FolderLockScope::CurrentFolder;
        local.grid_layout = Some(ThumbnailLayout::Normal);
        assert_eq!(
            for_visit(default, Some(ThumbnailLayout::Square), Some(&local)).layout,
            ThumbnailLayout::Normal
        );
        db.save_folder_lock(child, &local).unwrap();
        assert_eq!(restored(child).layout, ThumbnailLayout::Normal);
        assert_eq!(restored(r"C:\Folder\Child\Subfolder"), chosen);
        local.scope = FolderLockScope::Editable;
        local.grid_layout = Some(ThumbnailLayout::Square);
        db.save_folder_lock(child, &local).unwrap();
        assert_eq!(restored(child).layout, ThumbnailLayout::Square);
        assert_eq!(restored(r"C:\Folder\Child\Subfolder"), chosen);
        db.remove_folder_lock(child).unwrap();
        assert_eq!(restored(child), chosen);
        db.remove_folder_lock(parent).unwrap();
        assert_eq!(restored(child), default);
    }

    #[test]
    fn focusing_an_unlocked_panel_keeps_its_choice_and_an_older_lock_uses_appearance() {
        let mut panel = crate::tabs::test_panel_snapshot("C:\\");
        let mut locks = FolderLocks::default();
        panel.temporary_grid_layout = Some(ThumbnailLayout::Square);
        panel.apply_folder_lock(&locks);
        let default = GridPreferences {
            layout: ThumbnailLayout::Compact,
            ..Default::default()
        };
        assert_eq!(
            for_visit(default, panel.temporary_grid_layout, None).layout,
            ThumbnailLayout::Square
        );
        let lock = FolderLock {
            view_mode: ViewMode::Grid,
            grid_layout: None,
            sort_mode: panel.sort_mode,
            sort_descending: panel.sort_descending,
            folders_position: panel.folders_position,
            group_mode: panel.group_mode,
            group_descending: panel.group_descending,
            scope: FolderLockScope::CurrentFolder,
        };
        locks.local.insert(panel.path.clone(), lock);
        assert!(!panel.apply_folder_lock(&locks));
        assert!(panel.current_folder_locked);
        assert_eq!(panel.temporary_grid_layout, None);
        assert_eq!(
            for_visit(
                default,
                panel.temporary_grid_layout,
                locks.local.get(&panel.path)
            ),
            default
        );
    }
}
