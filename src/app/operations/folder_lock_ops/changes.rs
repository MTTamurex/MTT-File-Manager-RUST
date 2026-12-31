use super::{
    inherited_folder_lock, is_lockable_view_path, FolderLock, FolderLockScope, FolderLocks,
    ImageViewerApp,
};
use crate::domain::folder_lock::SubfolderChange;
use crate::domain::special_paths::is_virtual_path;
use crate::infrastructure::app_state_db::{AppStateDb, AppStateWriteError};

enum ViewChange {
    Save(FolderLock),
    Unlock,
    Reset,
    RemoveTree,
}

/// Keep edits local both at the root of a tree lock and underneath one.
fn unlocked_view(locks: &FolderLocks, path: &str) -> Option<FolderLock> {
    let inherited = inherited_folder_lock(locks, path).map(|(_, view)| view);
    if inherited.is_none() && locks.for_subfolders(path).is_none() {
        return None;
    }
    Some(FolderLock {
        scope: FolderLockScope::Editable,
        ..locks.local.get(path).or(inherited)?.clone()
    })
}

fn store_view(
    db: &AppStateDb,
    locks: &mut FolderLocks,
    path: &str,
    change: ViewChange,
) -> Result<(), AppStateWriteError> {
    let current = locks.local.get(path);
    let local_change = if current.is_some_and(|view| view.scope == FolderLockScope::Descendants) {
        SubfolderChange::Separate
    } else {
        SubfolderChange::Keep
    };
    let (view, subfolders) = match change {
        ViewChange::Save(view) if view.scope == FolderLockScope::Descendants => {
            (Some(view), SubfolderChange::Clear)
        }
        ViewChange::Save(view) => (Some(view), local_change),
        ViewChange::Unlock => (unlocked_view(locks, path), local_change),
        ViewChange::Reset => (None, local_change),
        ViewChange::RemoveTree if locks.subfolders.contains_key(path) => {
            db.remove_subfolder_lock(path)?;
            locks.subfolders.remove(path);
            return Ok(());
        }
        ViewChange::RemoveTree => (None, SubfolderChange::Clear),
    };

    db.write_folder_lock(path, view.as_ref(), subfolders)?;
    // Publish both changes only after the transaction has committed.
    match subfolders {
        SubfolderChange::Separate => {
            if let Some((source, tree)) = locks.local.remove_entry(path) {
                locks.subfolders.insert(source, tree);
            }
        }
        SubfolderChange::Clear => {
            locks.subfolders.remove(path);
        }
        SubfolderChange::Keep => {}
    }
    if let Some(view) = view {
        locks.local.insert(path.to_owned(), view);
    } else {
        locks.local.remove(path);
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

    fn store_current_folder_view(&mut self, change: ViewChange) -> bool {
        let path = &self.navigation_state.current_path;
        let subfolders_only = matches!(change, ViewChange::RemoveTree)
            && self.folder_locks.subfolders.contains_key(path);
        let restore = matches!(change, ViewChange::Reset | ViewChange::RemoveTree);
        if let Err(error) = store_view(&self.app_state_db, &mut self.folder_locks, path, change) {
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
        if subfolders_only {
            return true;
        }
        if restore {
            self.restore_folder_view();
            return true;
        }
        self.temporary_grid_layout = None;
        self.current_folder_locked = self
            .folder_locks
            .local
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
        self.store_current_folder_view(ViewChange::Save(view))
    }

    pub fn remove_current_folder_lock(&mut self) -> bool {
        if !self.current_folder_locked {
            return false;
        }
        self.store_current_folder_view(ViewChange::Unlock)
    }

    /// A separate rule belongs to the subfolders alone. Removing it must not
    /// reset a custom view on the root or modify locks further down the tree.
    pub(crate) fn remove_current_tree_lock(&mut self) -> bool {
        self.folder_locks
            .for_subfolders(&self.navigation_state.current_path)
            .is_some()
            && self.store_current_folder_view(ViewChange::RemoveTree)
    }

    /// Rejoin the nearest tree lock, or the ordinary defaults if it was removed.
    pub(crate) fn reset_current_folder_view(&mut self) -> bool {
        self.folder_locks
            .local
            .contains_key(&self.navigation_state.current_path)
            && self.store_current_folder_view(ViewChange::Reset)
    }

    fn restore_folder_view(&mut self) {
        let previous = self.view_mode;
        self.view_mode = self.view_mode_normal;
        self.apply_folder_settings_for_navigation();
        if self.view_mode != previous {
            self.finish_view_mode_change();
        }
        self.save_preferences();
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
            if view != previous && !self.store_current_folder_view(ViewChange::Save(view)) {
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
