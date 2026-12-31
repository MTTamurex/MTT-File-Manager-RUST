use crate::app::dual_panel::PanelSnapshot;
use crate::app::state::ImageViewerApp;
use crate::domain::folder_lock::{FolderLock, FolderLockScope, FolderLocks};
use crate::domain::special_paths::{is_tag_view_path, is_virtual_path, COMPUTER_VIEW_ID};
use std::path::Path;

mod changes;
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
    folder_locks: &'a FolderLocks,
    path: &str,
) -> Option<(&'a str, &'a FolderLock)> {
    if !is_lockable_view_path(path) {
        return None;
    }

    if let Some((source_path, lock)) = folder_locks.local.get_key_value(path) {
        return Some((source_path.as_str(), lock));
    }

    inherited_folder_lock(folder_locks, path)
}

/// Look past a local override, including an editable one. Only tree locks
/// participate, so the children of an exception still inherit normally.
fn inherited_folder_lock<'a>(
    folder_locks: &'a FolderLocks,
    path: &str,
) -> Option<(&'a str, &'a FolderLock)> {
    if is_virtual_path(path) {
        return None;
    }

    Path::new(path)
        .ancestors()
        .skip(1)
        .find_map(|ancestor| folder_locks.for_subfolders(ancestor.to_str()?))
}

impl PanelSnapshot {
    /// Resolve the inactive folder before the first watch or listing, without
    /// swapping panes or sorting an empty snapshot.
    pub(in crate::app) fn apply_startup_folder_lock(&mut self, locks: &FolderLocks) {
        if uses_tab_settings_on_startup(&self.path) {
            self.apply_folder_lock(locks);
        }
    }

    /// Returns whether the visible listing needs a new order or grouping.
    /// Rebuilding an unchanged projection discards the Gallery's measured ratios.
    pub(crate) fn apply_folder_lock(&mut self, locks: &FolderLocks) -> bool {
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
        self.current_folder_locked = lock.scope.is_locked();
        rebuild
    }
}

fn restored_group_view_mode(
    folder_locks: &FolderLocks,
    path: &str,
    saved_view_mode: Option<&str>,
    fallback_view_mode: crate::domain::file_entry::ViewMode,
) -> (crate::domain::file_entry::ViewMode, bool) {
    if let Some((_, lock)) = resolve_folder_lock(folder_locks, path) {
        (lock.view_mode, lock.scope.is_locked())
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

    pub(crate) fn inherited_lock_source(&self) -> Option<&str> {
        inherited_folder_lock(&self.folder_locks, &self.navigation_state.current_path)
            .map(|(source, _)| source)
    }

    pub(crate) fn editable_folder_view(&self) -> Option<&FolderLock> {
        self.folder_locks
            .local
            .get(&self.navigation_state.current_path)
            .filter(|view| view.scope == FolderLockScope::Editable)
    }

    /// Dual panes carry their view mode across ordinary navigation. Check the
    /// outgoing path before replacing it so an editable override stays local.
    pub(super) fn set_navigation_view_path(&mut self, path: String) {
        if self.dual_panel_enabled && self.editable_folder_view().is_some() {
            self.view_mode = self.view_mode_normal;
        }
        self.navigation_state.current_path = path;
    }

    fn apply_resolved_folder_settings(&mut self, view: &FolderLock) {
        self.view_mode = view.view_mode;
        self.temporary_grid_layout = None;
        self.sort_mode = view.sort_mode;
        self.sort_descending = view.sort_descending;
        self.folders_position = view.folders_position;
        self.group_mode = view.group_mode;
        self.group_descending = view.group_descending;
        self.current_folder_locked = view.scope.is_locked();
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
            self.apply_resolved_folder_settings(&resolved.lock);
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
    /// A saved folder view (locked or editable) wins over a tab's older snapshot.
    /// Ordinary folders keep their tab's own sort/view preferences.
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
            let order_changed = self.sort_mode != resolved.lock.sort_mode
                || self.sort_descending != resolved.lock.sort_descending
                || self.folders_position != resolved.lock.folders_position
                || self.group_mode != resolved.lock.group_mode
                || self.group_descending != resolved.lock.group_descending;
            self.apply_resolved_folder_settings(&resolved.lock);
            // Sorting replaces the projection that identifies a gallery's
            // measured rows, even when the order would be identical.
            if order_changed
                || self.current_grid_layout()
                    != Some(crate::domain::grid_preferences::ThumbnailLayout::Gallery)
            {
                self.sort_items();
            }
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

    pub(super) fn lock(scope: FolderLockScope) -> FolderLock {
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
        let mut locks = FolderLocks::from([(PARENT.into(), lock(FolderLockScope::Descendants))]);

        assert!(!panel.apply_folder_lock(&locks));
        assert!(panel.current_folder_locked);
        assert_eq!(panel.view_mode, ViewMode::Grid);
        locks.local.get_mut(PARENT).unwrap().sort_mode = SortMode::Date;
        assert!(panel.apply_folder_lock(&locks));
        assert_eq!(panel.sort_mode, SortMode::Date);
        locks.local.get_mut(PARENT).unwrap().group_mode = GroupMode::Size;
        assert!(panel.apply_folder_lock(&locks));
        assert_eq!(panel.group_mode, GroupMode::Size);
        assert!(!panel.apply_folder_lock(&locks));
        assert!(!panel.apply_folder_lock(&FolderLocks::default()));
        assert!(!panel.current_folder_locked);
        assert_eq!(panel.sort_mode, SortMode::Date);
    }

    #[test]
    fn exact_lock_wins_over_inherited_lock() {
        let locks = FolderLocks::from([
            (r"C:\Photos".into(), lock(FolderLockScope::Descendants)),
            (
                r"C:\Photos\Trips".into(),
                lock(FolderLockScope::CurrentFolder),
            ),
        ]);

        let (source, _) = resolve_folder_lock(&locks, r"C:\Photos\Trips").unwrap();

        assert_eq!(source, r"C:\Photos\Trips");
    }

    #[test]
    fn nearest_descendant_lock_is_inherited() {
        let locks = FolderLocks::from([
            (r"C:\Photos".into(), lock(FolderLockScope::Descendants)),
            (
                r"C:\Photos\Trips".into(),
                lock(FolderLockScope::Descendants),
            ),
        ]);

        let (source, _) = resolve_folder_lock(&locks, r"C:\Photos\Trips\2026\July").unwrap();

        assert_eq!(source, r"C:\Photos\Trips");
    }

    #[test]
    fn current_folder_scope_is_not_inherited() {
        let locks =
            FolderLocks::from([(r"C:\Photos".into(), lock(FolderLockScope::CurrentFolder))]);

        assert!(resolve_folder_lock(&locks, r"C:\Photos\Trips").is_none());
    }

    #[test]
    fn similarly_prefixed_path_is_not_a_descendant() {
        let locks = FolderLocks::from([(r"C:\Photos".into(), lock(FolderLockScope::Descendants))]);

        assert!(resolve_folder_lock(&locks, r"C:\Photos Archive\Trips").is_none());
    }

    #[test]
    fn virtual_views_do_not_inherit_locks() {
        let locks = FolderLocks::from([(
            COMPUTER_VIEW_ID.to_owned(),
            lock(FolderLockScope::Descendants),
        )]);

        assert!(resolve_folder_lock(&locks, "::computer::child").is_none());
    }

    #[test]
    fn current_exact_or_inherited_lock_overrides_saved_group_view_mode() {
        let mut lock = lock(FolderLockScope::Descendants);
        lock.view_mode = ViewMode::Miller;
        let locks = FolderLocks::from([(r"C:\Users\user\Documents\Project".to_owned(), lock)]);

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
        let locks = FolderLocks::default();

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
