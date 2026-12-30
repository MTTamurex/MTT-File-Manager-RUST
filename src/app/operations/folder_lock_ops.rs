use crate::app::dual_panel::PanelSnapshot;
use crate::app::state::ImageViewerApp;
use crate::domain::folder_lock::{FolderLock, FolderLockScope};
use crate::domain::special_paths::{is_tag_view_path, is_virtual_path, COMPUTER_VIEW_ID};
use rust_i18n::t;
use std::collections::HashMap;
use std::path::Path;

mod grid_layout;

pub(crate) fn is_lockable_view_path(path: &str) -> bool {
    !path.is_empty()
        && (path == COMPUTER_VIEW_ID || is_tag_view_path(path) || !is_virtual_path(path))
}

// Folders and same-tag reloads use the tab's settings. This PC has its own sort mode.
pub(in crate::app) fn uses_tab_settings_on_startup(path: &str) -> bool {
    path != COMPUTER_VIEW_ID && is_lockable_view_path(path)
}

#[derive(Debug, Clone)]
pub(crate) struct ResolvedFolderLock {
    pub source_path: String,
    pub lock: FolderLock,
}

fn resolve_folder_lock<'a>(
    folder_locks: &'a HashMap<String, FolderLock>,
    path: &str,
) -> Option<(&'a str, &'a FolderLock)> {
    if !is_lockable_view_path(path) {
        return None;
    }

    if let Some((source_path, lock)) = folder_locks.get_key_value(path) {
        return Some((source_path.as_str(), lock));
    }

    if is_virtual_path(path) {
        return None;
    }

    Path::new(path).ancestors().skip(1).find_map(|ancestor| {
        let ancestor = ancestor.to_str()?;
        let (source_path, lock) = folder_locks.get_key_value(ancestor)?;
        (lock.scope == FolderLockScope::Descendants).then_some((source_path.as_str(), lock))
    })
}

impl PanelSnapshot {
    /// Resolve the inactive folder before the first watch or listing, without
    /// swapping panes or sorting an empty snapshot.
    pub(in crate::app) fn apply_startup_folder_lock(
        &mut self,
        locks: &HashMap<String, FolderLock>,
    ) {
        if uses_tab_settings_on_startup(&self.path) {
            self.apply_folder_lock(locks);
        }
    }

    /// Returns whether the visible listing needs a new order or grouping.
    /// Rebuilding an unchanged projection discards the Gallery's measured ratios.
    pub(crate) fn apply_folder_lock(&mut self, locks: &HashMap<String, FolderLock>) -> bool {
        let Some((_, lock)) = resolve_folder_lock(locks, &self.path) else {
            self.current_folder_locked = false;
            return false;
        };
        let rebuild = self.sort_mode != lock.sort_mode
            || self.sort_descending != lock.sort_descending
            || self.folders_position != lock.folders_position
            || self.group_mode != lock.group_mode
            || self.group_descending != lock.group_descending;
        self.view_mode = lock.view_mode;
        self.temporary_grid_layout = None;
        self.sort_mode = lock.sort_mode;
        self.sort_descending = lock.sort_descending;
        self.folders_position = lock.folders_position;
        self.group_mode = lock.group_mode;
        self.group_descending = lock.group_descending;
        self.current_folder_locked = true;
        rebuild
    }
}

fn restored_group_view_mode(
    folder_locks: &HashMap<String, FolderLock>,
    path: &str,
    saved_view_mode: Option<&str>,
    fallback_view_mode: crate::domain::file_entry::ViewMode,
) -> (crate::domain::file_entry::ViewMode, bool) {
    if let Some((_, lock)) = resolve_folder_lock(folder_locks, path) {
        (lock.view_mode, true)
    } else {
        (
            saved_view_mode
                .map(crate::domain::file_entry::ViewMode::from_preference)
                .unwrap_or(fallback_view_mode),
            false,
        )
    }
}

impl ImageViewerApp {
    pub(crate) fn current_folder_lock_resolution(&self) -> Option<ResolvedFolderLock> {
        self.folder_lock_resolution_for_path(&self.navigation_state.current_path)
    }

    pub(crate) fn folder_lock_resolution_for_path(&self, path: &str) -> Option<ResolvedFolderLock> {
        resolve_folder_lock(&self.folder_locks, path).map(|(source_path, lock)| {
            ResolvedFolderLock {
                source_path: source_path.to_owned(),
                lock: lock.clone(),
            }
        })
    }

    pub(crate) fn group_restore_view_mode(
        &self,
        path: &str,
        saved_view_mode: Option<&str>,
        fallback_view_mode: crate::domain::file_entry::ViewMode,
    ) -> (crate::domain::file_entry::ViewMode, bool) {
        restored_group_view_mode(
            &self.folder_locks,
            path,
            saved_view_mode,
            fallback_view_mode,
        )
    }

    /// Capture and persist the current view settings for the selected scope.
    pub fn set_current_folder_lock(&mut self, scope: FolderLockScope) -> bool {
        let path = self.navigation_state.current_path.clone();
        if !is_lockable_view_path(&path)
            || (scope == FolderLockScope::Descendants && is_virtual_path(&path))
        {
            return false;
        }

        let lock = FolderLock {
            view_mode: self.view_mode,
            grid_layout: self.grid_layout_for_lock(),
            sort_mode: self.sort_mode,
            sort_descending: self.sort_descending,
            folders_position: self.folders_position,
            group_mode: self.group_mode,
            group_descending: self.group_descending,
            scope,
        };
        if let Err(error) = self.app_state_db.save_folder_lock(&path, &lock) {
            log::error!("[FOLDER-LOCK] Failed to save lock for {path:?}: {error}");
            self.notifications.error(
                t!(
                    "secondary_toolbar.lock_change_failed",
                    error = error.to_string()
                )
                .to_string(),
            );
            return false;
        }
        self.folder_locks.insert(path, lock);
        self.temporary_grid_layout = None;
        self.current_folder_locked = true;
        true
    }

    /// Remove only the lock defined directly on the current folder.
    pub fn remove_current_folder_lock(&mut self) -> bool {
        let path = self.navigation_state.current_path.clone();
        if !self.folder_locks.contains_key(&path) {
            return false;
        }

        if let Err(error) = self.app_state_db.remove_folder_lock(&path) {
            log::error!("[FOLDER-LOCK] Failed to remove lock for {path:?}: {error}");
            self.notifications.error(
                t!(
                    "secondary_toolbar.lock_change_failed",
                    error = error.to_string()
                )
                .to_string(),
            );
            return false;
        }

        self.folder_locks.remove(&path);
        if let Some(resolved) = self.current_folder_lock_resolution() {
            self.apply_resolved_folder_lock(&resolved);
        } else {
            self.current_folder_locked = false;
        }
        true
    }

    fn apply_resolved_folder_lock(&mut self, resolved: &ResolvedFolderLock) {
        self.apply_resolved_folder_settings(resolved);
        self.sort_items();
    }

    fn apply_resolved_folder_settings(&mut self, resolved: &ResolvedFolderLock) {
        self.view_mode = resolved.lock.view_mode;
        self.temporary_grid_layout = None;
        self.sort_mode = resolved.lock.sort_mode;
        self.sort_descending = resolved.lock.sort_descending;
        self.folders_position = resolved.lock.folders_position;
        self.group_mode = resolved.lock.group_mode;
        self.group_descending = resolved.lock.group_descending;
        self.current_folder_locked = true;
    }

    /// Called after navigating to a new folder.
    /// If the destination has a lock, applies the locked settings.
    /// If not, restores the "normal" (unlocked) settings so that locked-folder
    /// overrides don't bleed into unlocked folders.
    pub fn apply_folder_lock_if_present(&mut self) {
        self.apply_folder_lock_settings(true);
    }

    /// Navigation discards the old listing. Apply destination preferences without
    /// sorting or grouping that listing; the load/rebuild worker handles new rows.
    pub(crate) fn apply_folder_settings_for_navigation(&mut self) {
        self.apply_folder_lock_settings(false);
    }

    fn apply_folder_lock_settings(&mut self, rebuild_items: bool) {
        let lock_start = std::time::Instant::now();
        self.temporary_grid_layout = None;
        let path = self.navigation_state.current_path.clone();
        if !is_lockable_view_path(&path) {
            self.current_folder_locked = false;
            return;
        }
        if let Some(resolved) = self.current_folder_lock_resolution() {
            log::info!(
                "[FOLDER-LOCK] Applying lock for {:?} from {:?}: view={:?}, sort={:?}, desc={}, pos={:?}, scope={:?}",
                path,
                resolved.source_path,
                resolved.lock.view_mode,
                resolved.lock.sort_mode,
                resolved.lock.sort_descending,
                resolved.lock.folders_position,
                resolved.lock.scope,
            );
            self.apply_resolved_folder_settings(&resolved);
        } else {
            log::debug!(
                "[FOLDER-LOCK] No lock for {:?} (known locks: {})",
                path,
                self.folder_locks.len()
            );
            // Restore normal (unlocked) settings. In dual panel mode, each
            // panel owns its current view mode; using the global normal value
            // here would make navigation adopt whichever panel changed view
            // mode last.
            if !self.dual_panel_enabled || self.current_folder_locked {
                self.view_mode = self.view_mode_normal;
            }
            self.sort_mode = if path == COMPUTER_VIEW_ID {
                self.sort_mode_computer
            } else {
                self.sort_mode_normal
            };
            self.sort_descending = self.sort_descending_normal;
            self.folders_position = self.folders_position_normal;
            self.group_mode = self.group_mode_normal;
            self.group_descending = self.group_descending_normal;
            self.current_folder_locked = false;
        }

        if rebuild_items {
            self.sort_items();
        }

        let lock_ms = lock_start.elapsed().as_millis();
        if lock_ms > 20 {
            log::warn!(
                "[PERF-FOLDER-LOCK] apply_folder_lock_if_present took {}ms path={:?} locked={} known_locks={}",
                lock_ms,
                path,
                self.current_folder_locked,
                self.folder_locks.len(),
            );
        }
    }

    /// Like `apply_folder_lock_if_present`, but does **not** reset view/sort
    /// settings to the global "normal" defaults when no lock exists.
    ///
    /// Used when restoring a tab: the tab's own stored sort/view preferences
    /// must be preserved for unlocked folders. Only a lock override (if one
    /// exists for the current path) should win over the tab's saved state.
    pub fn apply_folder_lock_on_tab_restore(&mut self) {
        let path = self.navigation_state.current_path.clone();
        if !is_lockable_view_path(&path) {
            self.current_folder_locked = false;
            return;
        }
        if let Some(resolved) = self.current_folder_lock_resolution() {
            log::info!(
                "[FOLDER-LOCK] Applying lock (tab restore) for {:?} from {:?}: view={:?}, sort={:?}, desc={}, pos={:?}, scope={:?}",
                path,
                resolved.source_path,
                resolved.lock.view_mode,
                resolved.lock.sort_mode,
                resolved.lock.sort_descending,
                resolved.lock.folders_position,
                resolved.lock.scope,
            );
            self.apply_resolved_folder_lock(&resolved);
        } else {
            log::debug!(
                "[FOLDER-LOCK] No lock for {:?} on tab restore - preserving tab sort/view settings",
                path
            );
            // Do NOT reset to sort_mode_normal / view_mode_normal here.
            // The tab's own saved sort_mode/view_mode are already loaded into the
            // app state by sync_from_tab() before this call.
            self.current_folder_locked = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::file_entry::{FoldersPosition, GroupMode, SortMode, ViewMode};

    fn lock(scope: FolderLockScope) -> FolderLock {
        FolderLock {
            view_mode: ViewMode::Grid,
            grid_layout: None,
            sort_mode: SortMode::Name,
            sort_descending: false,
            folders_position: FoldersPosition::First,
            group_mode: GroupMode::None,
            group_descending: false,
            scope,
        }
    }

    #[test]
    fn panel_focus_applies_inherited_changes_and_only_rebuilds_for_order_or_grouping() {
        const PARENT: &str = r"C:\Folder";
        let mut panel = crate::tabs::test_panel_snapshot(r"C:\Folder\Child");
        let mut locks = HashMap::from([(PARENT.into(), lock(FolderLockScope::Descendants))]);

        assert!(!panel.apply_folder_lock(&locks));
        assert!(panel.current_folder_locked);
        assert_eq!(panel.view_mode, ViewMode::Grid);
        locks.get_mut(PARENT).unwrap().sort_mode = SortMode::Date;
        assert!(panel.apply_folder_lock(&locks));
        assert_eq!(panel.sort_mode, SortMode::Date);
        locks.get_mut(PARENT).unwrap().group_mode = GroupMode::Size;
        assert!(panel.apply_folder_lock(&locks));
        assert_eq!(panel.group_mode, GroupMode::Size);
        assert!(!panel.apply_folder_lock(&locks));
        assert!(!panel.apply_folder_lock(&HashMap::new()));
        assert!(!panel.current_folder_locked);
        assert_eq!(panel.sort_mode, SortMode::Date);
    }

    #[test]
    fn exact_lock_wins_over_inherited_lock() {
        let mut locks = HashMap::new();
        locks.insert(r"C:\Photos".to_owned(), lock(FolderLockScope::Descendants));
        locks.insert(
            r"C:\Photos\Trips".to_owned(),
            lock(FolderLockScope::CurrentFolder),
        );

        let (source, _) = resolve_folder_lock(&locks, r"C:\Photos\Trips").unwrap();

        assert_eq!(source, r"C:\Photos\Trips");
    }

    #[test]
    fn nearest_descendant_lock_is_inherited() {
        let mut locks = HashMap::new();
        locks.insert(r"C:\Photos".to_owned(), lock(FolderLockScope::Descendants));
        locks.insert(
            r"C:\Photos\Trips".to_owned(),
            lock(FolderLockScope::Descendants),
        );

        let (source, _) = resolve_folder_lock(&locks, r"C:\Photos\Trips\2026\July").unwrap();

        assert_eq!(source, r"C:\Photos\Trips");
    }

    #[test]
    fn current_folder_scope_is_not_inherited() {
        let mut locks = HashMap::new();
        locks.insert(
            r"C:\Photos".to_owned(),
            lock(FolderLockScope::CurrentFolder),
        );

        assert!(resolve_folder_lock(&locks, r"C:\Photos\Trips").is_none());
    }

    #[test]
    fn similarly_prefixed_path_is_not_a_descendant() {
        let mut locks = HashMap::new();
        locks.insert(r"C:\Photos".to_owned(), lock(FolderLockScope::Descendants));

        assert!(resolve_folder_lock(&locks, r"C:\Photos Archive\Trips").is_none());
    }

    #[test]
    fn virtual_views_do_not_inherit_locks() {
        let mut locks = HashMap::new();
        locks.insert(
            COMPUTER_VIEW_ID.to_owned(),
            lock(FolderLockScope::Descendants),
        );

        assert!(resolve_folder_lock(&locks, "::computer::child").is_none());
    }

    #[test]
    fn current_exact_or_inherited_lock_overrides_saved_group_view_mode() {
        let mut locks = HashMap::new();
        let mut lock = lock(FolderLockScope::Descendants);
        lock.view_mode = ViewMode::Miller;
        locks.insert(r"C:\Users\user\Documents\Project".to_owned(), lock);

        for path in [
            r"C:\Users\user\Documents\Project",
            r"C:\Users\user\Documents\Project\Folder",
        ] {
            assert_eq!(
                restored_group_view_mode(&locks, path, Some("list"), ViewMode::Grid),
                (ViewMode::Miller, true)
            );
        }
    }

    #[test]
    fn saved_group_view_mode_is_used_when_no_current_lock_applies() {
        let locks = HashMap::new();

        assert_eq!(
            restored_group_view_mode(
                &locks,
                r"C:\Users\user\Documents\Project",
                Some("list"),
                ViewMode::Grid
            ),
            (ViewMode::List, false)
        );
        assert_eq!(
            restored_group_view_mode(
                &locks,
                r"C:\Users\user\Documents\Project",
                None,
                ViewMode::Miller
            ),
            (ViewMode::Miller, false)
        );
    }
}
