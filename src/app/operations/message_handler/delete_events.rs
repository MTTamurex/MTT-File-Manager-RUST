//! Partial removals update memory; only terminal events run full refreshes.
use super::dual_panel_events::folder_key_for_match;
use crate::app::state::ImageViewerApp;
use crate::domain::special_paths::{is_search_view_path, is_virtual_path};
use crate::infrastructure::diagnostic_logger::navigation_trace::Stage;
use rustc_hash::FxHashSet;
use std::path::{Path, PathBuf};

fn matching_parent<'a>(parents: &'a [PathBuf], panel: &str) -> Option<&'a PathBuf> {
    let panel = folder_key_for_match(Path::new(panel));
    parents
        .iter()
        .find(|parent| folder_key_for_match(parent) == panel)
}

#[derive(Debug, PartialEq, Eq)]
enum DeleteTarget<'a> {
    Search,
    Folder(&'a PathBuf),
}

fn delete_targets<'a>(
    parents: &'a [PathBuf],
    active: &str,
    current_path_norm: &str,
    inactive: Option<&str>,
) -> (Option<DeleteTarget<'a>>, Option<DeleteTarget<'a>>) {
    let target = |view: &str, path: &str| {
        // A search spans many parents. Only physical folders need a final reload.
        if is_search_view_path(view) {
            return Some(DeleteTarget::Search);
        }
        if is_virtual_path(view) {
            return None;
        }
        matching_parent(parents, path).map(DeleteTarget::Folder)
    };
    (
        target(active, current_path_norm),
        inactive.and_then(|view| target(view, view)),
    )
}

// Both panels' resolvers need the original selection to confirm aliases.
// Other active views only retire exact paths. Return whether to clear the preview.
fn cleanup_outside_listing(
    active: Option<&DeleteTarget<'_>>,
    deleted: &[PathBuf],
    multi: &mut FxHashSet<PathBuf>,
    selected: Option<&PathBuf>,
) -> bool {
    if active.is_some() {
        return false;
    }
    for path in deleted {
        multi.remove(path);
    }
    selected.is_some_and(|path| deleted.contains(path))
}

#[cfg(feature = "notify-watcher")]
fn absorb_remove_event(
    activity: &crate::infrastructure::delete_engine::activity::DeleteActivity,
    event: &mut crate::app::state::TimestampedNotifyEvent,
) -> bool {
    if let Ok(notification) = &mut event.result {
        if matches!(notification.kind, notify::EventKind::Remove(_)) {
            notification.paths.retain(|path| !activity.contains(path));
            return notification.paths.is_empty() && !event.overflow && !notification.need_rescan();
        }
    }
    false
}

impl ImageViewerApp {
    #[cfg(feature = "notify-watcher")]
    pub(super) fn absorb_engine_remove_event(
        &self,
        event: &mut crate::app::state::TimestampedNotifyEvent,
    ) -> bool {
        absorb_remove_event(
            &self.file_operation_state.copy_runtime.delete_activity,
            event,
        )
    }

    pub(super) fn handle_delete_progress(
        &mut self,
        parent_folders: Vec<PathBuf>,
        deleted_paths: Vec<PathBuf>,
        current_path_norm: &str,
    ) {
        let _timing = Stage::new("delete_progress_apply");
        self.apply_deleted_paths(&parent_folders, deleted_paths, current_path_norm, false);
    }

    fn invalidate_deleted_parent_listings(&mut self, parents: &[PathBuf], refresh_covers: bool) {
        let _timing = Stage::new("delete_progress_parent_index_queue");
        self.invalidate_changed_listings(parents);
        for parent in parents {
            self.miller_columns.invalidate(parent);
            if let Some(panel) = &mut self.dual_panel_inactive_state {
                panel.miller_columns.invalidate(parent);
            }
            self.sidebar_tree.clear_children(parent);
            if refresh_covers {
                self.invalidate_folder_cover_state(parent);
            }
            self.clear_tab_cache_for_normalized_path(&Self::normalize_for_match(parent));
        }
    }

    pub(super) fn handle_delete_completed(
        &mut self,
        parent_folders: Vec<PathBuf>,
        deleted_paths: Vec<PathBuf>,
        current_path_norm: &str,
    ) {
        let reload_current =
            self.apply_deleted_paths(&parent_folders, deleted_paths, current_path_norm, true);
        if reload_current {
            self.loaded_path.clear();
            self.reload_current_folder_preserving_icon_cache();
        }
    }

    /// Returns whether the active folder still needs its final reload.
    fn apply_deleted_paths(
        &mut self,
        parent_folders: &[PathBuf],
        deleted_paths: Vec<PathBuf>,
        current_path_norm: &str,
        completed: bool,
    ) -> bool {
        let mut timing = Stage::new("delete_sizes");
        self.invalidate_content_ancestor_sizes(parent_folders);
        for parent in parent_folders {
            self.invalidate_folder_size_cache(parent);
        }
        // History pruning redirects both live and stored tabs. Retire the old
        // paths while their original spellings and load tokens are still known.
        timing.lap("delete_tab_snapshots");
        self.invalidate_listing_subtrees(&deleted_paths);
        // Either redirect can submit a load that immediately observes the parent's version.
        timing.lap("delete_progress_parent_snapshots");
        self.invalidate_deleted_parent_listings(parent_folders, completed);
        timing.lap("delete_navigation_history");
        let inactive_redirected = self.navigate_inactive_panel_after_deleted_paths(&deleted_paths);
        let current_folder_deleted =
            self.remove_deleted_paths_from_navigation_history(&deleted_paths);
        timing.lap("delete_directory_lookup");
        let (active, inactive) = delete_targets(
            parent_folders,
            &self.navigation_state.current_path,
            current_path_norm,
            self.dual_panel_inactive_path()
                .filter(|_| self.dual_panel_enabled),
        );
        timing.lap("delete_item_caches_and_index");
        let mut thumbnail_paths = Vec::new();
        for path in &deleted_paths {
            // Large delete batches include many paths never requested by the UI.
            // Retire only tracked thumbnails and scan pending uploads once.
            if self.cache_manager.has_thumbnail_state(path) {
                thumbnail_paths.push(path);
            }
            // The parent refresh cannot retire a deleted folder's own preview.
            if self.cache_manager.has_folder_preview_state(path)
                || self.scanned_folders.contains(path)
            {
                self.invalidate_listed_folder_preview(path);
            }
            if self.file_operation_state.pending_deletions.len() < 10_000 {
                self.file_operation_state
                    .pending_deletions
                    .insert(path.clone(), ());
            }
        }
        self.invalidate_thumbnail_paths(thumbnail_paths);
        if cleanup_outside_listing(
            active.as_ref(),
            &deleted_paths,
            &mut self.multi_selection,
            self.selected_file.as_ref().map(|file| &file.path),
        ) {
            self.selected_item = None;
            self.selected_file = None;
            self.selected_thumbnail = None;
            self.selected_metadata = None;
        }
        timing.lap("delete_active_listing_rebuild");
        if active.is_some() {
            self.remove_deleted_paths_from_listing(&deleted_paths, completed);
        }
        timing.lap("delete_inactive_listing_rebuild");
        if inactive.is_some() {
            self.with_inactive_panel(|app| {
                app.remove_deleted_paths_from_listing(&deleted_paths, completed);
            });
        }
        timing.lap("delete_tag_cleanup");
        self.clear_tag_assignments_for_paths(&deleted_paths);
        timing.lap("delete_disk_cache_queue");
        self.enqueue_disk_cache_invalidations_forced(deleted_paths);
        timing.lap("delete_redirect_navigation");
        // An inactive refresh can invalidate the same parent the active pane
        // is about to load. A redirected pane already started its own load.
        if completed && !inactive_redirected {
            if let Some(DeleteTarget::Folder(parent)) = inactive {
                self.reload_inactive_panel_if_matches(&[parent]);
            }
        }
        if current_folder_deleted {
            // Retire pathless errors from the old watch before switching folders.
            self.drain_pending_notify_events_after_folder_vanished();
            self.navigate_to_nearest_valid_ancestor();
        }
        completed && !current_folder_deleted && matches!(active, Some(DeleteTarget::Folder(_)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::BatchListingPath;
    use super::*;

    #[test]
    fn only_views_without_a_resolver_retire_exact_selection_early() {
        let folder = PathBuf::from(r"D:\Folder");
        let deleted = [folder.join("A.txt")];
        let exact = deleted.first();
        let sibling = folder.join("a.txt");
        let mut multi = FxHashSet::from_iter([deleted[0].clone(), sibling.clone()]);
        for target in [DeleteTarget::Search, DeleteTarget::Folder(&folder)] {
            let clear = cleanup_outside_listing(Some(&target), &deleted, &mut multi, exact);
            assert!(!clear && multi.contains(&deleted[0]));
        }
        let clear = cleanup_outside_listing(None, &deleted, &mut multi, exact);
        assert!(clear);
        let clear = cleanup_outside_listing(None, &deleted, &mut multi, Some(&sibling));
        assert!(!clear);
        assert_eq!(multi, FxHashSet::from_iter([sibling]));
    }

    #[test]
    fn delete_targets_follow_both_panels_and_only_reload_matching_folders() {
        use super::DeleteTarget::{Folder, Search};
        use crate::domain::special_paths::{
            search_view_path, tag_view_path, COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID,
        };

        let folder = r"D:\Folder\Child";
        let parents = [PathBuf::from(folder), PathBuf::from(r"E:\Folder")];
        let search = search_view_path(1, r"D:\Folder");
        let nested = search_view_path(2, folder);
        let tag = tag_view_path(1);
        let route = |active: &str, inactive: Option<&str>| {
            let key = ImageViewerApp::normalized_listing_path(active);
            delete_targets(&parents, active, &key, inactive)
        };

        assert_eq!(
            route(&search, Some(folder)),
            (Some(Search), Some(Folder(&parents[0])))
        );
        assert_eq!(
            route(folder, Some(&search)),
            (Some(Folder(&parents[0])), Some(Search))
        );
        assert_eq!(route(&search, Some(&nested)), (Some(Search), Some(Search)));
        assert_eq!(route(&search, None), (Some(Search), None));
        assert_eq!(
            route(folder, Some(r"E:\Folder")),
            (Some(Folder(&parents[0])), Some(Folder(&parents[1])))
        );
        for other in [
            r"D:\Other",
            tag.as_str(),
            COMPUTER_VIEW_ID,
            RECYCLE_BIN_VIEW_ID,
        ] {
            assert_eq!(route(other, Some(&search)), (None, Some(Search)));
            assert_eq!(route(&search, Some(other)), (Some(Search), None));
        }
    }

    #[test]
    fn next_result_matches_the_parent_after_a_delete_redirect() {
        use crate::application::navigation::NavigationHistory;

        let mut navigation = NavigationHistory::new(r"D:\Folder".into());
        navigation.navigate_to(r"D:\Folder\Child".into());
        let mut listing = BatchListingPath::default();
        let child = [PathBuf::from(r"D:\Folder\Child")];
        let parent = [PathBuf::from(r"D:\Folder")];

        let progress = listing.normalized(navigation.current_path().unwrap());
        assert_eq!(matching_parent(&child, progress), Some(&child[0]));
        assert!(matching_parent(&parent, progress).is_none());
        assert!(navigation.remove_paths_under(&child));

        let completion = listing.normalized(navigation.current_path().unwrap());
        assert_eq!(matching_parent(&parent, completion), Some(&parent[0]));
        assert!(matching_parent(&child, completion).is_none());
    }

    #[cfg(feature = "notify-watcher")]
    #[test]
    fn delayed_child_remove_does_not_match_the_watcher_after_the_last_result() {
        use notify::{event::RemoveKind, Event, EventKind};

        let mut listing = BatchListingPath::default();
        let delayed = Event::new(EventKind::Remove(RemoveKind::Folder))
            .add_path(PathBuf::from(r"\\?\D:\Folder\Child"));
        let last_result = listing.normalized(r"D:\Folder\Child");
        assert!(matching_parent(&delayed.paths, last_result).is_some());

        // No further operation result refreshes the key before the watcher.
        let watcher = listing.normalized(r"D:\Folder");
        let current = folder_key_for_match(Path::new(watcher));
        let removed = folder_key_for_match(&delayed.paths[0]);
        assert_ne!(removed, current);
        assert_eq!(removed.parent(), Some(current.as_path()));
    }

    #[test]
    fn parent_refresh_matches_panel_spellings_without_matching_a_sibling() {
        let parents = [
            PathBuf::from(r"\\?\UNC\server\share\Data"),
            PathBuf::from(r"R:\"),
        ];
        assert_eq!(
            matching_parent(&parents, "//server/share/./Data/"),
            Some(&parents[0])
        );
        assert_eq!(matching_parent(&parents, "r:"), Some(&parents[1]));
        assert!(matching_parent(&parents, r"\\server\share\Data2").is_none());
    }

    #[cfg(feature = "notify-watcher")]
    #[test]
    fn deletion_absorbs_only_owned_removals_preserving_unrelated_events_and_overflow() {
        use crate::app::state::TimestampedNotifyEvent;
        use crate::infrastructure::delete_engine::activity::DeleteActivity;
        use std::sync::Arc;
        use std::time::Instant;

        let activity = Arc::new(DeleteActivity::default());
        let _deletion = activity.begin(&[PathBuf::from(r"C:\Data\Folder")]);
        let make_event = || TimestampedNotifyEvent {
            received_at: Instant::now(),
            result: Ok(notify::Event::new(notify::EventKind::Remove(
                notify::event::RemoveKind::File,
            ))
            .add_path(PathBuf::from(r"C:\Data\Folder\file.txt"))),
            overflow: false,
        };
        assert!(absorb_remove_event(&activity, &mut make_event()));
        let mut mixed = make_event();
        mixed
            .result
            .as_mut()
            .unwrap()
            .paths
            .push(PathBuf::from(r"C:\Other\file.txt"));
        assert!(!absorb_remove_event(&activity, &mut mixed));
        assert_eq!(
            mixed.result.unwrap().paths,
            vec![PathBuf::from(r"C:\Other\file.txt")]
        );
        let mut overflow = make_event();
        overflow.overflow = true;
        assert!(!absorb_remove_event(&activity, &mut overflow));
        let mut rescan = make_event();
        rescan.result = rescan
            .result
            .map(|event| event.set_flag(notify::event::Flag::Rescan));
        assert!(!absorb_remove_event(&activity, &mut rescan));
        let retained = rescan.result.unwrap();
        assert!(retained.paths.is_empty() && retained.need_rescan());
        let mut created = make_event();
        created.result.as_mut().unwrap().kind =
            notify::EventKind::Create(notify::event::CreateKind::File);
        assert!(!absorb_remove_event(&activity, &mut created));
        assert_eq!(created.result.unwrap().paths.len(), 1);
    }
}
