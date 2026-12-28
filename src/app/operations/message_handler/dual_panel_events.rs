use crate::app::operations::folder_loading::tab_listing_path;
use crate::app::state::ImageViewerApp;
use crate::domain::special_paths::COMPUTER_VIEW_ID;
use std::path::{Path, PathBuf};

fn renamed_path_for_candidate(
    candidate: &Path,
    old_path: &Path,
    new_path: &Path,
) -> Option<PathBuf> {
    let candidate_clean = ImageViewerApp::clean_path(candidate);
    let old_clean = ImageViewerApp::clean_path(old_path);
    let new_clean = ImageViewerApp::clean_path(new_path);

    if folder_key_for_match(&candidate_clean) == folder_key_for_match(&old_clean) {
        return Some(new_clean);
    }

    let candidate_components: Vec<_> = candidate_clean.components().collect();
    let old_components: Vec<_> = old_clean.components().collect();

    if candidate_components.len() <= old_components.len() {
        return None;
    }

    let starts_with_old = old_components.iter().zip(candidate_components.iter()).all(
        |(old_component, candidate_component)| {
            old_component.as_os_str().to_string_lossy().to_lowercase()
                == candidate_component
                    .as_os_str()
                    .to_string_lossy()
                    .to_lowercase()
        },
    );

    if !starts_with_old {
        return None;
    }

    let mut renamed = new_clean;
    for component in candidate_components.iter().skip(old_components.len()) {
        renamed.push(component.as_os_str());
    }
    Some(renamed)
}

fn parent_path_for_deleted_panel(path: &Path) -> Option<String> {
    let parent = path.parent()?;
    if parent.as_os_str().is_empty() {
        None
    } else {
        Some(parent.to_string_lossy().to_string())
    }
}

/// Normalized folder key tolerant of trailing separators, used to match a
/// panel path against folders affected by file operations. `Path::parent()`
/// of `C:\x\a.jpg` yields `C:\x` while a drive-root parent yields `C:\`;
/// panel paths may carry either form, so trailing separators are ignored.
pub(super) fn folder_key_for_match(path: &Path) -> PathBuf {
    folder_path_for_load(&crate::domain::file_tag::normalize_tag_path_key(path))
}

/// A probe echoes the requested folder. Resolve namespace and root aliases
/// without folding any component of that folder or its descendants.
pub(super) fn probed_folder_key(path: &Path) -> PathBuf {
    let Some(view) = path.to_str() else {
        return path.to_owned();
    };
    let key = crate::domain::file_tag::normalize_tag_path_text(view);
    if key.is_empty() {
        // A lone root separator must never become a prefix of every history entry.
        path.to_owned()
    } else {
        folder_path_for_load(&key)
    }
}

pub(super) fn folder_path_for_load(path: &str) -> PathBuf {
    if path.len() == 2 && path.ends_with(':') {
        PathBuf::from(format!("{path}\\"))
    } else {
        PathBuf::from(path)
    }
}

/// Match once per panel. The loader keeps the panel's own path spelling.
pub(super) fn panel_matches_affected_folder(
    panel_path: &str,
    folders: &[impl AsRef<Path>],
) -> bool {
    let panel = folder_key_for_match(Path::new(panel_path));
    folders
        .iter()
        .any(|folder| folder_key_for_match(folder.as_ref()) == panel)
}

fn inactive_panel_reload_target(
    dual_panel_enabled: bool,
    inactive_path: &str,
    affected_folders: &[&PathBuf],
) -> Option<PathBuf> {
    (dual_panel_enabled && panel_matches_affected_folder(inactive_path, affected_folders))
        .then(|| folder_path_for_load(inactive_path))
}

/// Computer and Recycle Bin refresh independently. The inactive loader routes
/// searches and tags to their own handlers without reading a directory.
pub(super) fn inactive_operation_refresh(
    panel: &crate::app::dual_panel::PanelSnapshot,
) -> (bool, Option<PathBuf>) {
    use crate::domain::special_paths::{is_virtual_path, RECYCLE_BIN_VIEW_ID};

    let view = panel.path.as_str();
    if panel.is_computer_view
        || panel.is_recycle_bin_view
        || matches!(view, COMPUTER_VIEW_ID | RECYCLE_BIN_VIEW_ID)
    {
        return (false, None);
    }
    let directory = (!is_virtual_path(view)).then(|| tab_listing_path(view).into_owned());
    (true, directory)
}

/// The caller already invalidated the parents and checked the active filter.
/// Mark any other listing spellings before either panel observes a version.
pub(super) fn prepare_transfer_reloads(
    matches_inactive: impl FnOnce(&str) -> bool,
    active: Option<&str>,
    inactive: Option<&str>,
    dirty: &crate::infrastructure::directory_dirty_registry::DirectoryDirtyRegistry,
    mut invalidate: impl FnMut(&Path),
) -> (bool, bool) {
    let inactive = inactive.filter(|view| matches_inactive(view));
    for view in active.into_iter().chain(inactive) {
        let path = tab_listing_path(view);
        if !dirty.is_dirty(&path) {
            invalidate(&path);
        }
    }
    (active.is_some(), inactive.is_some())
}

fn deleted_root_for_panel<'a>(candidate: &Path, deleted: &'a [PathBuf]) -> Option<&'a PathBuf> {
    let candidate = folder_key_for_match(candidate);
    deleted
        .iter()
        .filter(|root| candidate.starts_with(folder_key_for_match(root)))
        .min_by_key(|root| folder_key_for_match(root).components().count())
}

impl ImageViewerApp {
    pub(super) fn inactive_panel_path_matches(&self, path: &Path) -> bool {
        if !self.dual_panel_enabled {
            return false;
        }

        let Some(snapshot) = self.dual_panel_inactive_state.as_ref() else {
            return false;
        };
        if snapshot.is_computer_view
            || snapshot.is_recycle_bin_view
            || crate::domain::special_paths::is_virtual_path(&snapshot.path)
        {
            return false;
        }

        super::watcher_reload::same_reload_folder(Path::new(&snapshot.path), path)
    }

    pub(super) fn navigate_inactive_panel_after_deleted_paths(
        &mut self,
        deleted_paths: &[PathBuf],
    ) -> bool {
        if !self.dual_panel_enabled {
            return false;
        }

        let Some(inactive) = self.dual_panel_inactive_state.as_mut() else {
            return false;
        };

        let Some(deleted_root) = deleted_root_for_panel(Path::new(&inactive.path), deleted_paths)
        else {
            return false;
        };

        inactive
            .navigation
            .remove_paths_under(std::slice::from_ref(deleted_root));
        if let Some(parent) = deleted_root.parent().filter(|p| !p.as_os_str().is_empty()) {
            self.invalidate_listing_and_snapshots(parent);
        }
        self.navigate_inactive_panel_to_parent_of_deleted_path(deleted_root)
    }

    /// Both callers have already retired listings and pruned the affected histories.
    pub(super) fn navigate_inactive_panel_to_parent_of_deleted_path(
        &mut self,
        deleted_path: &Path,
    ) -> bool {
        if !self.dual_panel_enabled {
            return false;
        }

        let target_parent = parent_path_for_deleted_panel(deleted_path);
        log::warn!(
            "[DualPanel] Inactive panel folder vanished: {}",
            deleted_path.display()
        );

        self.with_inactive_panel(|app| {
            app.loaded_path.clear();
            app.items = std::sync::Arc::new(Vec::new());
            app.group_projection = std::sync::Arc::new(Default::default());
            app.all_items_mut().clear();
            app.selected_item = None;
            app.selected_file = None;
            app.selected_thumbnail = None;
            app.selected_metadata = None;
            app.multi_selection.clear();
            app.selection_anchor = None;

            if let Some(parent_path) = target_parent {
                app.navigation_state
                    .navigation
                    .navigate_to(parent_path.clone());
                app.navigation_state.current_path = parent_path.clone();
                app.navigation_state.path_input = parent_path;
                app.navigation_state.is_computer_view = false;
                app.navigation_state.is_recycle_bin_view = false;
                app.apply_folder_lock_if_present();
                app.load_folder_for_inactive();
            } else {
                app.navigation_state
                    .navigation
                    .navigate_to(COMPUTER_VIEW_ID.to_string());
                app.setup_computer_view();
            }
        });

        true
    }

    /// Reload the inactive dual panel if its folder matches any of the given paths.
    /// Used when file operations or external watcher events may have affected
    /// the inactive panel's folder contents.
    pub(in crate::app::operations) fn reload_inactive_panel_if_matches(
        &mut self,
        folders: &[&PathBuf],
    ) {
        let Some(inactive_path) = self
            .dual_panel_inactive_state
            .as_ref()
            .map(|snapshot| snapshot.path.clone())
        else {
            return;
        };
        let Some(reload_folder) =
            inactive_panel_reload_target(self.dual_panel_enabled, &inactive_path, folders)
        else {
            return;
        };

        log::info!(
            "[DualPanel] Inactive panel folder affected by change, reloading: {}",
            inactive_path
        );

        self.invalidate_listing_and_snapshots(&reload_folder);

        self.with_inactive_panel(|app| {
            app.reload_folder_for_inactive();
        });
    }

    pub(super) fn apply_rename_to_inactive_panel_if_affected(
        &mut self,
        old_path: &Path,
        new_path: &Path,
        invalidated_covers: &mut std::collections::HashSet<PathBuf>,
    ) -> Option<PathBuf> {
        if !self.dual_panel_enabled {
            return None;
        }

        let inactive_path = self
            .dual_panel_inactive_state
            .as_ref()
            .map(|snapshot| PathBuf::from(&snapshot.path))?;

        let old_clean = Self::clean_path(old_path);
        let new_clean = Self::clean_path(new_path);
        let inactive_norm = folder_key_for_match(&inactive_path);
        let inactive_is_renamed_path =
            renamed_path_for_candidate(&inactive_path, &old_clean, &new_clean);

        let inactive_shows_rename_parent = [old_clean.parent(), new_clean.parent()]
            .into_iter()
            .flatten()
            .any(|parent| folder_key_for_match(parent) == inactive_norm);

        if inactive_is_renamed_path.is_none() && !inactive_shows_rename_parent {
            return None;
        }

        // The notify batch invalidates listings even for single-sided events.
        // A prior create or write may have invalidated only the listing.
        for parent in [old_clean.parent(), new_clean.parent()]
            .into_iter()
            .flatten()
        {
            if invalidated_covers.insert(parent.to_owned()) {
                self.invalidate_folder_cover_state(parent);
            }
        }

        log::info!(
            "[DualPanel] Inactive panel affected by external rename: {} -> {}",
            old_clean.display(),
            new_clean.display()
        );

        self.with_inactive_panel(|app| {
            if let Some(renamed_path) = inactive_is_renamed_path {
                let renamed_path_string = renamed_path.to_string_lossy().to_string();
                app.navigation_state.current_path = renamed_path_string.clone();
                app.navigation_state.path_input = renamed_path_string.clone();
                if let Some(current_history_path) = app
                    .navigation_state
                    .navigation
                    .paths
                    .get_mut(app.navigation_state.navigation.current_index)
                {
                    *current_history_path = renamed_path_string;
                }

                app.loaded_path.clear();
                app.items = std::sync::Arc::new(Vec::new());
                app.group_projection = std::sync::Arc::new(Default::default());
                app.all_items_mut().clear();
                app.selected_item = None;
                app.selected_file = None;
                app.selected_thumbnail = None;
                app.selected_metadata = None;
                app.multi_selection.clear();
                app.selection_anchor = None;
                app.load_folder_for_inactive();
                Some(renamed_path)
            } else {
                // Both parents are queued for the batch reload, including
                // when a streaming or failed listing rejects this update.
                app.try_apply_rename_to_ui(&old_clean, &new_clean);
                None
            }
        })?
    }
}

#[cfg(test)]
mod transfer_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renamed_path_for_candidate_matches_exact_folder_case_insensitively() {
        let renamed = renamed_path_for_candidate(
            Path::new(r"D:\Old"),
            Path::new(r"d:\old"),
            Path::new(r"D:\New"),
        )
        .expect("exact renamed folder should translate");

        assert_eq!(
            ImageViewerApp::normalize_for_match(&renamed),
            ImageViewerApp::normalize_for_match(Path::new(r"D:\New"))
        );
    }

    #[test]
    fn renamed_path_for_candidate_preserves_descendant_suffix() {
        let renamed = renamed_path_for_candidate(
            Path::new(r"D:\Old\Child\Leaf"),
            Path::new(r"D:\Old"),
            Path::new(r"D:\New"),
        )
        .expect("descendant of renamed folder should translate");

        assert_eq!(
            ImageViewerApp::normalize_for_match(&renamed),
            ImageViewerApp::normalize_for_match(Path::new(r"D:\New\Child\Leaf"))
        );
    }

    #[test]
    fn renamed_path_for_candidate_ignores_unrelated_path() {
        assert!(renamed_path_for_candidate(
            Path::new(r"D:\Other"),
            Path::new(r"D:\Old"),
            Path::new(r"D:\New"),
        )
        .is_none());
    }

    #[test]
    fn parent_path_for_deleted_panel_returns_parent_folder() {
        assert_eq!(
            parent_path_for_deleted_panel(Path::new(r"D:\Teste")),
            Some(r"D:\".to_string())
        );
    }

    #[test]
    fn path_is_same_or_descendant_matches_descendant_case_insensitively() {
        let deleted = [PathBuf::from(r"d:\teste")];
        assert_eq!(
            deleted_root_for_panel(Path::new(r"D:\Teste\Sub"), &deleted),
            Some(&deleted[0])
        );
    }

    #[test]
    fn path_is_same_or_descendant_rejects_common_prefix_sibling() {
        let deleted = [PathBuf::from(r"D:\Teste")];
        assert!(deleted_root_for_panel(Path::new(r"D:\Teste 10"), &deleted).is_none());
    }

    #[test]
    fn inactive_panel_redirect_skips_all_deleted_ancestors_in_the_batch() {
        let deleted = [
            PathBuf::from("c:/Data/Folder/Child"),
            PathBuf::from(r"\??\C:\Data\Folder"),
            PathBuf::from(r"C:\Data\Folder2"),
        ];
        let panel = Path::new(r"\\?\C:\Data\Folder\Child\Open");
        assert_eq!(deleted_root_for_panel(panel, &deleted), Some(&deleted[1]));
    }

    #[test]
    fn folder_key_for_match_ignores_trailing_separator() {
        assert_eq!(
            folder_key_for_match(Path::new(r"D:\Images\")),
            folder_key_for_match(Path::new(r"d:\images"))
        );
    }

    #[test]
    fn folder_key_for_match_equates_drive_root_forms() {
        assert_eq!(
            folder_key_for_match(Path::new(r"D:")),
            folder_key_for_match(Path::new(r"D:\"))
        );
    }

    #[test]
    fn folder_key_for_match_ignores_extended_path_prefix() {
        assert_eq!(
            folder_key_for_match(Path::new(r"\\?\D:\Images")),
            folder_key_for_match(Path::new(r"D:\Images\"))
        );
    }

    #[test]
    fn folder_key_for_match_keeps_distinct_folders_distinct() {
        assert_ne!(
            folder_key_for_match(Path::new(r"D:\Images")),
            folder_key_for_match(Path::new(r"D:\Images 2"))
        );
    }

    #[test]
    fn move_completion_routes_reload_to_inactive_destination_without_focus_change() {
        let source = PathBuf::from(r"D:\Source");
        let destination = PathBuf::from(r"E:\Destination");
        let affected_folders = [&source, &destination];

        let reload_target =
            inactive_panel_reload_target(true, r"E:\Destination\", &affected_folders);

        assert_eq!(reload_target, Some(PathBuf::from(r"E:\Destination\")));
    }

    #[test]
    fn move_completion_does_not_route_reload_when_dual_panel_is_disabled() {
        let source = PathBuf::from(r"D:\Source");
        let destination = PathBuf::from(r"E:\Destination");
        let affected_folders = [&source, &destination];

        let reload_target =
            inactive_panel_reload_target(false, r"E:\Destination", &affected_folders);

        assert_eq!(reload_target, None);
    }

    #[test]
    fn reload_target_uses_the_inactive_panel_path_spelling() {
        let operation_path = PathBuf::from(r"\\?\x:\folder\");
        let affected_folders = [&operation_path];

        let reload_target = inactive_panel_reload_target(true, r"X:\folder", &affected_folders);

        assert_eq!(reload_target, Some(PathBuf::from(r"X:\folder")));
    }

    #[test]
    fn reload_target_expands_drive_root_for_folder_loading() {
        let operation_path = PathBuf::from(r"X:\");
        let affected_folders = [&operation_path];

        let reload_target = inactive_panel_reload_target(true, r"X:", &affected_folders);

        assert_eq!(reload_target, Some(PathBuf::from(r"X:\")));
    }
}
