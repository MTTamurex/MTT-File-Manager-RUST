use super::{
    inherited_folder_lock, is_lockable_view_path, FolderLock, FolderLockScope, ImageViewerApp,
};
use crate::domain::special_paths::is_virtual_path;
use crate::infrastructure::app_state_db::{AppStateDb, AppStateWriteError};
use std::collections::HashMap;

/// Removing a local lock under a tree lock would immediately lock the folder
/// again. Keep the currently visible settings as an editable, exact-path entry.
fn unlocked_view(locks: &HashMap<String, FolderLock>, path: &str) -> Option<FolderLock> {
    let (_, inherited) = inherited_folder_lock(locks, path)?;
    Some(FolderLock {
        scope: FolderLockScope::Editable,
        ..locks.get(path).unwrap_or(inherited).clone()
    })
}

fn store_view(
    db: &AppStateDb,
    locks: &mut HashMap<String, FolderLock>,
    path: &str,
    view: Option<FolderLock>,
) -> Result<(), AppStateWriteError> {
    if let Some(view) = view {
        db.save_folder_lock(path, &view)?;
        locks.insert(path.to_owned(), view);
    } else {
        db.remove_folder_lock(path)?;
        locks.remove(path);
    }
    Ok(())
}

impl ImageViewerApp {
    fn capture_folder_view(&self, scope: FolderLockScope) -> FolderLock {
        FolderLock {
            view_mode: self.view_mode,
            grid_layout: self.grid_layout_for_lock(),
            sort_mode: self.sort_mode,
            sort_descending: self.sort_descending,
            folders_position: self.folders_position,
            group_mode: self.group_mode,
            group_descending: self.group_descending,
            scope,
        }
    }

    fn store_current_folder_view(&mut self, view: Option<FolderLock>) -> bool {
        let path = &self.navigation_state.current_path;
        if let Err(error) = store_view(&self.app_state_db, &mut self.folder_locks, path, view) {
            log::error!("[FOLDER-LOCK] Failed to save folder view: {error}");
            self.notifications.error(
                rust_i18n::t!(
                    "secondary_toolbar.lock_change_failed",
                    error = error.to_string()
                )
                .to_string(),
            );
            return false;
        }
        self.temporary_grid_layout = None;
        self.current_folder_locked = self
            .folder_locks
            .get(path)
            .is_some_and(|view| view.scope.is_locked());
        true
    }

    pub fn set_current_folder_lock(&mut self, scope: FolderLockScope) -> bool {
        let path = &self.navigation_state.current_path;
        if !scope.is_locked()
            || !is_lockable_view_path(path)
            || (scope == FolderLockScope::Descendants && is_virtual_path(path))
        {
            return false;
        }
        let mut view = self.capture_folder_view(scope);
        if let Some(local) = self.editable_folder_view() {
            view.grid_layout = view.grid_layout.or(local.grid_layout);
        }
        self.store_current_folder_view(Some(view))
    }

    pub fn remove_current_folder_lock(&mut self) -> bool {
        if !self.current_folder_locked {
            return false;
        }
        let view = unlocked_view(&self.folder_locks, &self.navigation_state.current_path);
        self.store_current_folder_view(view)
    }

    /// Rejoin the nearest tree lock, or the ordinary defaults if it was removed.
    pub(crate) fn reset_current_folder_view(&mut self) -> bool {
        if !self
            .folder_locks
            .contains_key(&self.navigation_state.current_path)
            || !self.store_current_folder_view(None)
        {
            return false;
        }
        let previous = self.view_mode;
        self.view_mode = self.view_mode_normal;
        self.apply_folder_settings_for_navigation();
        if self.view_mode != previous {
            self.finish_view_mode_change();
        }
        self.save_preferences();
        true
    }

    /// Commit a change to the live view before rebuilding the listing. A local
    /// edit must never update the defaults, even if the database write fails.
    pub(crate) fn save_view_change(&mut self, update_defaults: impl FnOnce(&mut Self)) -> bool {
        if let Some(previous) = self.editable_folder_view().cloned() {
            let mut view = self.capture_folder_view(FolderLockScope::Editable);
            // A layout choice can also switch into Grid. Keep the last choice
            // when switching away from Grid or editing another setting.
            view.grid_layout = self
                .temporary_grid_layout
                .take()
                .or(previous.grid_layout)
                .or(view.grid_layout);
            if view != previous && !self.store_current_folder_view(Some(view)) {
                self.apply_resolved_folder_settings(&previous);
                return false;
            }
        } else {
            update_defaults(self);
        }
        self.save_preferences();
        true
    }
}

#[cfg(test)]
mod tests;
