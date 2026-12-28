use crate::app::init_workers::CoverScan;
use crate::app::operations::folder_loading::tab_listing_path;
use crate::app::state::ImageViewerApp;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

mod deleted_rows;
mod watcher_entry;

const FOLDER_COVER_REFRESH_DEBOUNCE: Duration = Duration::from_secs(2);
const MAX_PENDING_FOLDER_COVER_REFRESHES: usize = 500;
const MAX_PENDING_FOLDER_COVER_REMOVALS: usize = 256;
const MAX_FOLDER_COVER_REMOVE_ATTEMPTS_PER_FRAME: usize = 8;
const FOLDER_COVER_REMOVE_FRAME_BUDGET: Duration = Duration::from_millis(2);
const FOLDER_COVER_REMOVE_SHUTDOWN_BUDGET: Duration = Duration::from_millis(40);
const FOLDER_COVER_REMOVE_SHUTDOWN_BUSY_RETRY: Duration = Duration::from_millis(1);
const FOLDER_COVER_REMOVE_BUSY_RETRY: Duration = Duration::from_millis(100);
const FOLDER_COVER_REMOVE_FAILED_RETRY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DebounceQueueAction {
    Inserted,
    Updated,
    Dropped,
}

fn upsert_debounced_path(
    entries: &mut Vec<(PathBuf, Instant, CoverScan)>,
    path: &Path,
    due_at: Instant,
    max_entries: usize,
    scan: CoverScan,
) -> DebounceQueueAction {
    if let Some(existing) = entries
        .iter_mut()
        .find(|(existing_path, _, _)| existing_path.as_path() == path)
    {
        // Actual writes restart the quiet period. A failed preview can be
        // requested more often than the debounce delay; never let those
        // repeated failures postpone cover discovery indefinitely.
        if scan == CoverScan::Discover {
            existing.1 = due_at;
            existing.2 = scan;
        }
        DebounceQueueAction::Updated
    } else if entries.len() >= max_entries {
        DebounceQueueAction::Dropped
    } else {
        entries.push((path.to_path_buf(), due_at, scan));
        DebounceQueueAction::Inserted
    }
}

fn take_due_debounced_paths(
    entries: &mut Vec<(PathBuf, Instant, CoverScan)>,
    now: Instant,
) -> Vec<(PathBuf, CoverScan)> {
    entries
        .extract_if(.., |(_, refresh_at, _)| now >= *refresh_at)
        .map(|(path, _, scan)| (path, scan))
        .collect()
}

fn upsert_pending_folder_cover_removal(
    entries: &mut std::collections::BTreeMap<PathBuf, (Instant, bool)>,
    path: &Path,
    retry_at: Instant,
    rescan_after_remove: bool,
    max_entries: usize,
) -> DebounceQueueAction {
    if let Some((existing_retry_at, existing_rescan)) = entries.get_mut(path) {
        *existing_retry_at = (*existing_retry_at).min(retry_at);
        *existing_rescan |= rescan_after_remove;
        DebounceQueueAction::Updated
    } else if entries.len() >= max_entries {
        // Keep the existing set. This makes overload behavior independent of
        // BTreeMap iteration order and prevents old retries from being starved.
        DebounceQueueAction::Dropped
    } else {
        entries.insert(path.to_path_buf(), (retry_at, rescan_after_remove));
        DebounceQueueAction::Inserted
    }
}

fn run_folder_cover_removals_with_budget<Clock, Attempt>(
    entries: &mut std::collections::BTreeMap<PathBuf, (Instant, bool)>,
    due_by: Option<Instant>,
    max_attempts: usize,
    deadline: Instant,
    mut clock: Clock,
    mut attempt: Attempt,
) -> usize
where
    Clock: FnMut() -> Instant,
    Attempt: FnMut(&Path, bool) -> Option<Instant>,
{
    let mut candidates: Vec<(Instant, PathBuf)> = entries
        .iter()
        .filter(|(_, (retry_at, _))| due_by.is_none_or(|now| *retry_at <= now))
        .map(|(path, (retry_at, _))| (*retry_at, path.clone()))
        .collect();
    candidates.sort_unstable_by(|(left_due, left_path), (right_due, right_path)| {
        left_due
            .cmp(right_due)
            .then_with(|| left_path.cmp(right_path))
    });
    candidates.truncate(max_attempts);

    let mut attempts = 0;
    for (_, path) in candidates {
        if clock() >= deadline {
            break;
        }

        let Some((_, rescan_after_remove)) = entries.remove(&path) else {
            continue;
        };
        if let Some(retry_at) = attempt(&path, rescan_after_remove) {
            let action = upsert_pending_folder_cover_removal(
                entries,
                &path,
                retry_at,
                rescan_after_remove,
                MAX_PENDING_FOLDER_COVER_REMOVALS,
            );
            debug_assert_ne!(action, DebounceQueueAction::Dropped);
        }
        attempts += 1;
    }

    attempts
}

impl ImageViewerApp {
    fn finish_folder_cover_removal(&self, folder_path: &Path, rescan_after_remove: bool) {
        if rescan_after_remove {
            let _ = self
                .cover_worker_sender
                .send(folder_path.to_path_buf(), CoverScan::Discover);
        }
    }

    fn defer_folder_cover_removal(
        &mut self,
        folder_path: &Path,
        retry_after: Duration,
        rescan_after_remove: bool,
    ) {
        let retry_at = Instant::now() + retry_after;
        let action = upsert_pending_folder_cover_removal(
            &mut self.pending_folder_cover_removals,
            folder_path,
            retry_at,
            rescan_after_remove,
            MAX_PENDING_FOLDER_COVER_REMOVALS,
        );
        if action == DebounceQueueAction::Dropped {
            log::debug!(
                "[FOLDER-COVERS] Removal retry queue full; leaving {:?} for future revalidation",
                folder_path
            );
        }
        self.schedule_next_folder_cover_removal_repaint();
    }

    fn schedule_next_folder_cover_removal_repaint(&self) {
        if let Some(next_retry) = self
            .pending_folder_cover_removals
            .values()
            .map(|(retry_at, _)| *retry_at)
            .min()
        {
            self.ui_ctx
                .request_repaint_after(next_retry.saturating_duration_since(Instant::now()));
        }
    }

    pub(crate) fn remove_folder_cover_without_blocking(
        &mut self,
        folder_path: &Path,
        rescan_after_remove: bool,
    ) {
        use crate::infrastructure::app_state_db::FolderCoverRemoveOutcome;

        if let Some((_, pending_rescan)) = self.pending_folder_cover_removals.get_mut(folder_path) {
            *pending_rescan |= rescan_after_remove;
            self.schedule_next_folder_cover_removal_repaint();
            return;
        }

        match self.app_state_db.try_remove_folder_cover(folder_path) {
            FolderCoverRemoveOutcome::Removed => {
                self.finish_folder_cover_removal(folder_path, rescan_after_remove);
            }
            FolderCoverRemoveOutcome::Busy => {
                self.defer_folder_cover_removal(
                    folder_path,
                    FOLDER_COVER_REMOVE_BUSY_RETRY,
                    rescan_after_remove,
                );
            }
            FolderCoverRemoveOutcome::Failed(error) => {
                log::warn!(
                    "[FOLDER-COVERS] Failed to remove cover for {:?}: {error}; retrying",
                    folder_path
                );
                self.defer_folder_cover_removal(
                    folder_path,
                    FOLDER_COVER_REMOVE_FAILED_RETRY,
                    rescan_after_remove,
                );
            }
        }
    }

    pub(super) fn process_pending_folder_cover_removals(&mut self) {
        if self.pending_folder_cover_removals.is_empty() {
            return;
        }

        use crate::infrastructure::app_state_db::FolderCoverRemoveOutcome;

        let now = Instant::now();
        let deadline = now + FOLDER_COVER_REMOVE_FRAME_BUDGET;
        let app_state_db = Arc::clone(&self.app_state_db);
        let cover_worker_sender = self.cover_worker_sender.clone();
        run_folder_cover_removals_with_budget(
            &mut self.pending_folder_cover_removals,
            Some(now),
            MAX_FOLDER_COVER_REMOVE_ATTEMPTS_PER_FRAME,
            deadline,
            Instant::now,
            |folder_path, rescan_after_remove| match app_state_db
                .try_remove_folder_cover(folder_path)
            {
                FolderCoverRemoveOutcome::Removed => {
                    if rescan_after_remove {
                        let _ = cover_worker_sender
                            .send(folder_path.to_path_buf(), CoverScan::Discover);
                    }
                    None
                }
                FolderCoverRemoveOutcome::Busy => {
                    Some(Instant::now() + FOLDER_COVER_REMOVE_BUSY_RETRY)
                }
                FolderCoverRemoveOutcome::Failed(error) => {
                    log::warn!(
                        "[FOLDER-COVERS] Retry failed for {:?}: {error}",
                        folder_path
                    );
                    Some(Instant::now() + FOLDER_COVER_REMOVE_FAILED_RETRY)
                }
            },
        );

        self.schedule_next_folder_cover_removal_repaint();
    }

    pub(crate) fn flush_pending_folder_cover_removals_for_shutdown(&mut self) {
        if self.pending_folder_cover_removals.is_empty() {
            return;
        }

        use crate::infrastructure::app_state_db::FolderCoverRemoveOutcome;

        let started = Instant::now();
        let deadline = started + FOLDER_COVER_REMOVE_SHUTDOWN_BUDGET;
        let app_state_db = Arc::clone(&self.app_state_db);
        let cover_worker_sender = self.cover_worker_sender.clone();
        for (retry_at, _) in self.pending_folder_cover_removals.values_mut() {
            *retry_at = started;
        }

        while !self.pending_folder_cover_removals.is_empty() && Instant::now() < deadline {
            let now = Instant::now();
            let attempts = run_folder_cover_removals_with_budget(
                &mut self.pending_folder_cover_removals,
                Some(now),
                MAX_PENDING_FOLDER_COVER_REMOVALS,
                deadline,
                Instant::now,
                |folder_path, rescan_after_remove| match app_state_db
                    .try_remove_folder_cover(folder_path)
                {
                    FolderCoverRemoveOutcome::Removed => {
                        if rescan_after_remove {
                            let _ = cover_worker_sender
                                .send(folder_path.to_path_buf(), CoverScan::Discover);
                        }
                        None
                    }
                    FolderCoverRemoveOutcome::Busy => {
                        Some(Instant::now() + FOLDER_COVER_REMOVE_SHUTDOWN_BUSY_RETRY)
                    }
                    FolderCoverRemoveOutcome::Failed(error) => {
                        log::warn!(
                            "[FOLDER-COVERS] Shutdown removal failed for {:?}: {error}",
                            folder_path
                        );
                        Some(Instant::now() + FOLDER_COVER_REMOVE_FAILED_RETRY)
                    }
                },
            );

            let Some(next_retry) = self
                .pending_folder_cover_removals
                .values()
                .map(|(retry_at, _)| *retry_at)
                .min()
            else {
                break;
            };
            if next_retry >= deadline {
                break;
            }
            if attempts == 0 || next_retry > Instant::now() {
                std::thread::sleep(
                    next_retry
                        .saturating_duration_since(Instant::now())
                        .min(Duration::from_millis(1)),
                );
            }
        }

        if !self.pending_folder_cover_removals.is_empty() {
            log::warn!(
                "[FOLDER-COVERS] Shutdown flush left {} removal(s) for future revalidation after {:?}",
                self.pending_folder_cover_removals.len(),
                started.elapsed()
            );
        }
    }

    fn path_matches_normalized(candidate: &Path, target_norm: &str) -> bool {
        Self::normalize_for_match(candidate) == target_norm
    }

    pub(super) fn is_known_directory_path(&self, path: &Path) -> bool {
        if crate::infrastructure::windows::is_drive_root_path(path) {
            return true;
        }

        let path_norm = Self::normalize_for_match(path);

        self.all_items
            .iter()
            .any(|item| item.is_dir && Self::path_matches_normalized(&item.path, &path_norm))
            || self
                .items
                .iter()
                .any(|item| item.is_dir && Self::path_matches_normalized(&item.path, &path_norm))
            || self.selected_file.as_ref().is_some_and(|item| {
                item.is_dir && Self::path_matches_normalized(&item.path, &path_norm)
            })
            || self.has_panel_tab_snapshot_for_path(path)
    }

    pub(super) fn register_changed_folder_for_path(
        &self,
        changed_path: &Path,
        out: &mut std::collections::HashSet<PathBuf>,
    ) {
        let cleaned = Self::clean_path(changed_path);
        let is_known_dir = self.is_known_directory_path(&cleaned);

        if is_known_dir || cleaned.extension().is_none() {
            out.insert(cleaned.clone());
            if let Some(parent) = cleaned.parent() {
                out.insert(parent.to_path_buf());
            }
        } else if let Some(parent) = cleaned.parent() {
            out.insert(parent.to_path_buf());
        }
    }

    /// Watcher paths have already passed through `clean_path`. Mark the batch
    /// first so workers can skip deleted files while the queues are drained.
    fn evict_deleted_path_caches(&mut self, paths: &[PathBuf]) {
        for path in paths {
            if self.file_operation_state.pending_deletions.len() >= 10_000 {
                break;
            }
            self.file_operation_state
                .pending_deletions
                .insert(path.clone(), ());
        }
        self.invalidate_thumbnail_paths(paths);
        for path in paths {
            let is_known_directory = self.is_known_directory_path(path);
            self.invalidate_metadata_for_path(path);
            crate::app::live_file_size::invalidate_live_file_size(
                path,
                &mut self.live_file_size_cache,
                &mut self.live_file_size_loading,
            );
            self.disk_cache.remove_cache_for_path(path);
            self.app_state_db.remove_covers_for_path(path);

            // A deleted folder can later be reached through navigation history.
            if is_known_directory || self.cache_manager.has_folder_preview_state(path) {
                self.invalidate_listed_folder_preview(path);
            }
        }
        self.enqueue_disk_cache_invalidations_forced(paths.to_vec());
    }

    pub(super) fn normalized_listing_path(view: &str) -> String {
        Self::normalize_for_match(&tab_listing_path(view))
    }

    pub(in crate::app::operations) fn normalize_for_match(p: &Path) -> String {
        let s = p.to_string_lossy().to_lowercase();
        if let Some(stripped) = s.strip_prefix(r"\\?\unc\") {
            format!(r"\\{stripped}")
        } else if let Some(stripped) = s.strip_prefix(r"\\?\") {
            stripped.to_string()
        } else {
            s
        }
    }

    pub(super) fn clean_path(p: &Path) -> PathBuf {
        let s = p.to_string_lossy();
        if s.get(..8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"\\?\UNC\"))
        {
            PathBuf::from(format!(r"\\{}", &s[8..]))
        } else if let Some(stripped) = s.strip_prefix(r"\\?\") {
            PathBuf::from(stripped)
        } else {
            p.to_path_buf()
        }
    }

    pub(super) fn refresh_cached_sync_status_for_path(&mut self, path: &Path) -> bool {
        let cleaned = Self::clean_path(path);
        let Some(status) = crate::infrastructure::onedrive::sync_status_for_path(&cleaned) else {
            return false;
        };

        let path_norm = Self::normalize_for_match(&cleaned);
        let mut updated_any = false;

        for item in self.all_items_mut().iter_mut() {
            if Self::path_matches_normalized(&item.path, &path_norm) && item.sync_status != status {
                item.sync_status = status;
                updated_any = true;
            }
        }

        let items = Arc::make_mut(&mut self.items);
        for item in items.iter_mut() {
            if Self::path_matches_normalized(&item.path, &path_norm) && item.sync_status != status {
                item.sync_status = status;
                updated_any = true;
            }
        }

        if let Some(selected) = self.selected_file.as_mut() {
            if Self::path_matches_normalized(&selected.path, &path_norm)
                && selected.sync_status != status
            {
                selected.sync_status = status;
                updated_any = true;
            }
        }

        if updated_any {
            self.ui_ctx.request_repaint();
        }

        updated_any
    }

    pub(super) fn invalidate_folder_cover_state(&mut self, folder: &Path) {
        let folder_path = folder.to_path_buf();

        self.invalidate_listed_folder_preview(&folder_path);

        // A sibling rename or deletion can change the chosen cover. The file
        // itself may still be visible in the other pane, or about to be remapped
        // by the rename handler. Its own change event retires its pixels.
        super::cover_updates::CoverUpdate::Invalidated(folder).apply(self, |_| {});

        self.enqueue_disk_cache_invalidations(vec![folder_path.clone()]);
        self.remove_folder_cover_without_blocking(&folder_path, true);
    }

    pub(super) fn invalidate_directory_caches(&mut self, path: &Path) {
        self.invalidate_directory_listing_caches(path);
        self.invalidate_folder_cover_state(path);
    }

    pub(super) fn invalidate_listing_storage(&self, path: &Path, recursive: bool) {
        if recursive {
            self.directory_dirty_registry.mark_dirty_recursive(path);
            self.directory_cache.invalidate_children(path);
        } else {
            self.directory_dirty_registry.mark_dirty(path);
            self.directory_cache.invalidate(path);
        }
        if let Some(index) = &self.directory_index {
            if !index.invalidate_later(vec![(path.to_path_buf(), recursive)]) {
                log::warn!("[DirectoryIndex] Could not queue listing cleanup");
            }
        }
    }

    pub(in crate::app::operations) fn invalidate_listing_and_snapshots(&mut self, path: &Path) {
        self.invalidate_changed_listings(&[path]);
    }

    pub(super) fn invalidate_directory_listing_caches(&mut self, path: &Path) {
        self.invalidate_listing_and_snapshots(path);
        self.miller_columns.invalidate(path);
        if let Some(snapshot) = self.dual_panel_inactive_state.as_mut() {
            snapshot.miller_columns.invalidate(path);
        }
        // A directory cache invalidation means the folder's contents may have
        // changed. Invalidate folder-size caches here too so callers do not
        // need to remember to clear size separately from cover/listing state.
        self.invalidate_folder_size_cache(path);
        self.invalidate_content_ancestor_sizes(&[path.to_path_buf()]);
    }

    fn watcher_listing_ready(&self) -> bool {
        watcher_entry::listing_ready(
            self.is_loading_folder,
            self.pending_all_items_clear,
            self.folder_load_error.is_some(),
        )
    }

    fn remove_watcher_entry(
        &mut self,
        index: Option<usize>,
        matches: impl Fn(&Path) -> bool,
    ) -> bool {
        let Some(idx) = index else {
            return false;
        };
        self.all_items_mut().remove(idx);
        self.invalidate_and_schedule_items_rebuild();

        watcher_entry::remove_visible_row(
            &mut self.items,
            &mut self.multi_selection,
            &mut self.selected_item,
            &mut self.selection_anchor,
            &matches,
        );
        self.total_items = self.items.len();

        if self
            .selected_file
            .as_ref()
            .is_some_and(|selected| matches(&selected.path))
        {
            self.selected_item = None;
            self.selected_file = None;
            self.selected_thumbnail = None;
            self.selected_metadata = None;
        }

        self.rebuild_group_projection();

        true
    }

    /// Batch variant of remove_watcher_entry: removes multiple paths
    /// from all_items/items in a single O(n) pass instead of O(n*m) per-path scans.
    ///
    /// Used by the watcher during REMOVE event floods to avoid repeated linear
    /// searches when deleting many files at once.
    pub(super) fn batch_remove_deleted_paths_from_ui(&mut self, paths: &[PathBuf]) -> bool {
        if paths.is_empty() {
            return false;
        }

        self.evict_deleted_path_caches(paths);
        self.remove_deleted_paths_from_listing(paths, false)
    }

    /// Memory-only removal for engine batches; persistent cleanup is queued separately.
    pub(super) fn remove_deleted_paths_from_listing(
        &mut self,
        paths: &[PathBuf],
        completed: bool,
    ) -> bool {
        let removed = deleted_rows::remove(
            paths,
            completed,
            crate::domain::special_paths::search_base_from_view_path(
                &self.navigation_state.current_path,
            ),
            &mut self.all_items,
            &mut self.items,
            &mut self.multi_selection,
            &mut self.selected_file,
            &mut self.selected_item,
            &mut self.selection_anchor,
        );
        if removed.selected_file {
            self.selected_thumbnail = None;
            self.selected_metadata = None;
        }
        if removed.rows {
            // A reload can leave the old row only in the visible snapshot.
            self.items_revision = self.items_revision.wrapping_add(1);
            self.invalidate_and_schedule_items_rebuild();
            self.total_items = self.items.len();
            self.rebuild_group_projection();
        }
        removed.rows
    }

    pub(super) fn try_add_created_path_to_ui(&mut self, path: &Path) -> bool {
        if !self.watcher_listing_ready() {
            return false;
        }

        let cleaned = Self::clean_path(path);
        let Some((attributes, target)) = watcher_entry::resolve_creation(
            &self.navigation_state.current_path,
            &cleaned,
            |path| {
                (!crate::infrastructure::onedrive::is_cloud_sync_path(path)
                    && !crate::infrastructure::io_priority::is_network_or_virtual(path))
                .then(|| crate::infrastructure::windows::get_file_attributes(path))
            },
            self.show_hidden_files,
            &self.all_items,
            &self.items,
        ) else {
            return false;
        };

        if let Some(index) = target.index {
            // A duplicate notification can still change the row's visibility.
            if !attributes.include {
                return self.remove_watcher_entry(target.index, target.matches);
            }
            let existing = &self.all_items[index];
            return existing.is_hidden == attributes.is_hidden
                && existing.is_dir == (attributes.is_directory || existing.is_archive());
        }

        self.file_operation_state.pending_deletions.remove(&cleaned);
        self.invalidate_thumbnail_paths([&cleaned]);
        self.invalidate_metadata_for_path(&cleaned);
        crate::app::live_file_size::invalidate_live_file_size(
            &cleaned,
            &mut self.live_file_size_cache,
            &mut self.live_file_size_loading,
        );
        if attributes.is_directory {
            self.invalidate_listed_folder_preview(&cleaned);
        }
        if !attributes.include {
            return true;
        }
        let mut entry = crate::domain::file_entry::FileEntry::from_path(
            cleaned.clone(),
            attributes.is_directory,
        );
        attributes.apply_to(&mut entry);

        self.invalidate_and_schedule_items_rebuild();
        self.all_items_mut().push(entry.clone());

        if watcher_entry::matches_filters(
            &entry,
            &self.search_query,
            self.active_tag_filter_ids().as_deref(),
            &self.tag_assignments_normalized,
        ) {
            Arc::make_mut(&mut self.items).push(entry);
            self.total_items = self.items.len();
            self.rebuild_group_projection();
        }

        self.pending_items_rebuild = true;
        self.pending_items_count = self.pending_items_count.saturating_add(1);
        self.ui_ctx.request_repaint();

        log::debug!(
            "[FS-WATCH] Added created path to UI incrementally: {:?}",
            cleaned
        );
        true
    }

    #[cfg(feature = "notify-watcher")]
    pub(super) fn move_watcher_rename_tags(&mut self, old: &Path, new: &Path) {
        // The inactive panel handles the pair before this call, the active one
        // afterwards. A case-folded tag remap could rename a sibling in either.
        let preserve = |panel: &str| watcher_entry::preserve_rows_on_tag_move(panel, old, new);
        self.move_tag_assignments_with_renamed_panels(
            &[(old.to_owned(), new.to_owned())],
            preserve(&self.navigation_state.current_path),
            self.dual_panel_inactive_path().is_some_and(preserve),
        );
    }

    pub(super) fn try_apply_rename_to_ui(&mut self, old_path: &Path, new_path: &Path) -> bool {
        let cleaned_old = Self::clean_path(old_path);
        let cleaned_new = Self::clean_path(new_path);

        // Mark old path as pending deletion (remove from pending if new
        // path was previously pending — handles the OneDrive early-return
        // case in try_add_created_path_to_ui).
        self.file_operation_state
            .pending_deletions
            .insert(cleaned_old.clone(), ());
        self.file_operation_state
            .pending_deletions
            .remove(&cleaned_new);

        // Move the persistent row before retiring the source caches, even
        // when the listing needs a full reload.
        self.app_state_db
            .rename_cached_file_entry(&cleaned_old, &cleaned_new);
        self.evict_deleted_path_caches(std::slice::from_ref(&cleaned_old));
        self.app_state_db.invalidate_cached_file_entry(&cleaned_old);

        // Resolve both endpoints before removing the source or its selection.
        if !self.watcher_listing_ready() {
            return false;
        }
        let Some([old_in_panel, new_in_panel]) = watcher_entry::rename_parents(
            &self.navigation_state.current_path,
            &cleaned_old,
            &cleaned_new,
        ) else {
            return false;
        };
        let Some([old, new]) =
            watcher_entry::resolve_rename(&cleaned_old, &cleaned_new, &self.all_items, &self.items)
        else {
            return false;
        };
        let matches_old = old.matches;
        let matches_new = new.matches;
        let focused = self
            .selected_file
            .as_ref()
            .is_some_and(|selected| matches_old(&selected.path));
        let anchored = self
            .selection_anchor
            .and_then(|index| self.items.get(index))
            .is_some_and(|item| matches_old(&item.path));
        let multi_count = self.multi_selection.len();

        let removed_old = self.remove_watcher_entry(old.index, &matches_old);
        if !new_in_panel {
            // A prior operation may already have updated the source row's path.
            // Remove that row and its old selection without evicting the destination.
            return removed_old
                || (old_in_panel
                    && self.remove_watcher_entry(new.index, |path| {
                        matches_old(path) || matches_new(path)
                    }));
        }
        // Removing the old row cannot satisfy a reload required by the destination.
        if !self.try_add_created_path_to_ui(&cleaned_new) {
            return false;
        }
        self.rebuild_group_projection();

        if !removed_old {
            // The old path may survive only in the selection.
            self.multi_selection.retain(|path| !matches_old(path));
        }
        if focused {
            self.selected_thumbnail = None;
            self.selected_metadata = None;
        }
        watcher_entry::RenameSelection {
            focused,
            anchored,
            multiple: self.multi_selection.len() < multi_count,
        }
        .restore(
            &self.items,
            matches_new,
            &mut self.selected_item,
            &mut self.selected_file,
            &mut self.selection_anchor,
            &mut self.multi_selection,
        );

        true
    }

    pub(super) fn request_watcher_auto_reload(&mut self) {
        let now = Instant::now();
        if self.queue_current_watcher_reload(now) {
            self.last_auto_reload = now;
            // Request repaint at exactly the debounce deadline so the reload
            // fires as soon as the debounce elapses, regardless of idle state.
            self.ui_ctx.request_repaint_after(Duration::from_millis(
                crate::ui::theme::AUTO_RELOAD_MS.saturating_add(25),
            ));
        }
    }

    pub(in crate::app) fn invalidate_folder_size_cache(&mut self, folder: &Path) {
        self.invalidate_folder_size_for_change(folder, "listing_change");
    }

    pub(super) fn invalidate_folder_size_for_change(
        &mut self,
        folder: &Path,
        reason: &'static str,
    ) {
        self.invalidate_folder_size_cache_with_options(folder, true, reason);
    }

    pub(in crate::app) fn invalidate_folder_size_cache_without_revalidation(
        &mut self,
        folder: &Path,
    ) {
        self.invalidate_folder_size_cache_with_options(folder, false, "manual_refresh");
    }

    fn invalidate_folder_size_cache_with_options(
        &mut self,
        folder: &Path,
        schedule_revalidation: bool,
        reason: &'static str,
    ) {
        let folder_path = folder.to_path_buf();
        let now = std::time::Instant::now();
        self.folder_size_state
            .trace_invalidation(&folder_path, reason);
        if schedule_revalidation {
            // Confirmed triplets were captured on completion. Never promote a
            // progress/size-only cache entry while handling an invalidation.
            self.folder_size_state
                .reschedule_panel_revalidation_if_stale(&folder_path, now);
        }
        // Ordinary notifications invalidate results by epoch, but must not
        // restart a full-tree scan on every write. Explicit invalidations without
        // revalidation (manual refresh) still cancel immediately.
        let was_loading =
            !schedule_revalidation && self.folder_size_state.cancel_active_request(&folder_path);
        self.folder_size_state.cache.pop(&folder_path);
        if !schedule_revalidation {
            self.folder_size_state.clear_failure(&folder_path);
        }
        // Also clear the batch (list-view) cache so the next render re-fetches.
        self.folder_size_state
            .invalidate_calculated_folder_size(&folder_path);

        // Bump per-path invalidation epoch so that any in-flight batch
        // worker result (carrying its request_epoch) is detected as stale
        // and discarded in process_folder_size_results.
        *self
            .folder_size_state
            .batch_invalidation_epoch
            .entry(folder_path.clone())
            .or_insert(0) += 1;

        if schedule_revalidation {
            // The service validates the live directory identity. This single
            // delayed pass only covers changes still in transit through USN.
            let delay = self
                .folder_size_state
                .schedule_revalidation(folder_path, now);
            self.ui_ctx
                .request_repaint_after(delay + std::time::Duration::from_millis(25));
        } else {
            self.folder_size_state.cancel_revalidation(&folder_path);
            if self
                .folder_size_state
                .panel_stale_cache
                .contains(&folder_path)
            {
                // A manual refresh must still update a preserved summary, but
                // needs no journal-settling delay or placeholder in the UI.
                self.folder_size_state
                    .panel_deferred_revalidation
                    .insert(folder_path, now);
            }
        }

        if was_loading {
            self.folder_size_state.cancel.store(true, Ordering::Release);
        }
    }

    pub(super) fn clear_tab_cache_for_normalized_path(&mut self, path_norm: &str) {
        for tab in self.tab_manager.tabs.iter_mut() {
            if tab.items.is_empty() && tab.all_items.is_empty() {
                continue;
            }
            if Self::normalized_listing_path(&tab.path) == path_norm {
                tab.items = Arc::new(Vec::new());
                tab.all_items = Arc::new(Vec::new());
                tab.items_snapshot_compact = false;
                tab.total_items = 0;
                tab.items_revision = tab.items_revision.wrapping_add(1);
                tab.group_projection = Arc::new(Default::default());
            }
        }
    }

    pub(super) fn should_ignore_watcher_path(
        &self,
        path: &Path,
        internal_cache_root_norm: Option<&str>,
        internal_cache_root_prefix: Option<&str>,
    ) -> bool {
        let cleaned = Self::clean_path(path);
        let cleaned_norm = Self::normalize_for_match(&cleaned);
        let is_internal_cache_event = match (internal_cache_root_norm, internal_cache_root_prefix) {
            (Some(root), Some(prefix)) => cleaned_norm == root || cleaned_norm.starts_with(prefix),
            _ => false,
        };

        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        is_internal_cache_event
            || name.starts_with("dumpstack.log")
            || name.starts_with("hiberfil.sys")
            || name.starts_with("pagefile.sys")
            || name.starts_with("swapfile.sys")
            || name == "desktop.ini"
            || name == "thumbs.db"
    }

    pub(super) fn apply_folder_content_change_invalidations(
        &mut self,
        folders_with_changed_contents: std::collections::HashSet<PathBuf>,
        pending_disk_cache_invalidations: &mut Vec<PathBuf>,
    ) {
        if folders_with_changed_contents.is_empty() {
            return;
        }

        log::debug!(
            "[MTIME-SCHED] apply_folder_content_change_invalidations: {} folders changed, current_path={}",
            folders_with_changed_contents.len(),
            self.navigation_state.current_path
        );
        for fp in &folders_with_changed_contents {
            log::debug!("[MTIME-SCHED]   changed folder: {:?}", fp);
        }

        let current_path_norm = Self::normalized_listing_path(&self.navigation_state.current_path);
        for folder_path in &folders_with_changed_contents {
            let folder_norm = Self::normalize_for_match(folder_path);
            super::panel_tab_cache::invalidate_cached_panel_tab_listings(self, &folder_norm);
            if folder_norm != current_path_norm {
                self.directory_cache.invalidate(folder_path);
                self.clear_tab_cache_for_normalized_path(&folder_norm);
            }
            pending_disk_cache_invalidations.push(folder_path.clone());
            self.schedule_folder_cover_refresh(folder_path);

            if let Some(parent) = folder_path.parent() {
                if !folders_with_changed_contents.contains(parent) {
                    let parent_norm = Self::normalize_for_match(parent);
                    self.directory_cache.invalidate(parent);
                    super::panel_tab_cache::invalidate_cached_panel_tab_listings(
                        self,
                        &parent_norm,
                    );
                    self.clear_tab_cache_for_normalized_path(&parent_norm);
                }
            }
        }

        let mut scheduled_any = false;
        for folder_path in &folders_with_changed_contents {
            if crate::infrastructure::onedrive::is_cloud_sync_path(folder_path) {
                log::debug!(
                    "[MTIME-SCHED] Skipping cloud sync folder: {:?}",
                    folder_path
                );
                continue;
            }
            if crate::infrastructure::io_priority::is_network_or_virtual(folder_path) {
                log::debug!(
                    "[MTIME-SCHED] Skipping network/virtual folder: {:?}",
                    folder_path
                );
                continue;
            }

            let folder_norm = Self::normalize_for_match(folder_path);
            let is_visible = self.all_items.iter().any(|item| {
                item.is_dir
                    && (item.path == *folder_path
                        || Self::normalize_for_match(&item.path) == folder_norm)
            });
            if !is_visible {
                log::debug!(
                    "[MTIME-SCHED] Folder NOT visible in listing, skipping: {:?} (norm={:?})",
                    folder_path,
                    folder_norm
                );
                continue;
            }

            let child_key = folder_mtime::path_key(folder_path);
            let recheck_at = Instant::now() + Duration::from_secs(2);
            if let Some(existing) = self
                .pending_folder_mtime_recheck
                .iter_mut()
                .find(|(p, _)| p == &child_key)
            {
                existing.1 = recheck_at;
                log::debug!(
                    "[MTIME-SCHED] Debounce push for folder: {:?}",
                    folder_path.file_name().unwrap_or_default()
                );
            } else {
                if self.pending_folder_mtime_recheck.len() >= 500 {
                    log::warn!(
                        "[MTIME-SCHED] Pending mtime recheck list full (500), dropping: {:?}",
                        folder_path.file_name().unwrap_or_default()
                    );
                    continue;
                }
                log::debug!(
                    "[MTIME-SCHED] Scheduled mtime recheck for folder: {:?} (due in 2s)",
                    folder_path.file_name().unwrap_or_default()
                );
                self.pending_folder_mtime_recheck
                    .push((child_key, recheck_at));
            }
            scheduled_any = true;
        }

        if scheduled_any {
            self.ui_ctx
                .request_repaint_after(Duration::from_millis(2500));
        }
    }

    pub(crate) fn schedule_folder_cover_refresh(&mut self, folder_path: &Path) {
        self.queue_folder_cover_refresh(folder_path, CoverScan::Discover);
    }

    pub(crate) fn retry_folder_cover_refresh(&mut self, folder_path: &Path) {
        self.queue_folder_cover_refresh(folder_path, CoverScan::Validate);
    }

    fn queue_folder_cover_refresh(&mut self, folder_path: &Path, scan: CoverScan) {
        let refresh_at = Instant::now() + FOLDER_COVER_REFRESH_DEBOUNCE;

        match upsert_debounced_path(
            &mut self.pending_folder_cover_refresh,
            folder_path,
            refresh_at,
            MAX_PENDING_FOLDER_COVER_REFRESHES,
            scan,
        ) {
            DebounceQueueAction::Updated if scan == CoverScan::Validate => return,
            DebounceQueueAction::Updated => {
                log::debug!(
                    "[FOLDER-COVER-SCHED] Debounce push for folder: {:?}",
                    folder_path.file_name().unwrap_or_default()
                );
            }
            DebounceQueueAction::Inserted => {
                log::debug!(
                    "[FOLDER-COVER-SCHED] Scheduled cover refresh for folder: {:?} (due in {}ms)",
                    folder_path.file_name().unwrap_or_default(),
                    FOLDER_COVER_REFRESH_DEBOUNCE.as_millis()
                );
            }
            DebounceQueueAction::Dropped => {
                // A retained full-size texture would suppress recovery after
                // the queue drains. Retire only folders with work or pixels.
                let folder = folder_path.to_path_buf();
                if self.cache_manager.has_folder_preview_state(&folder) {
                    self.invalidate_listed_folder_preview(&folder);
                    if scan == CoverScan::Discover {
                        let _ = self.cover_worker_sender.send(folder, scan);
                    }
                }
                log::warn!(
                    "[FOLDER-COVER-SCHED] Pending cover refresh list full ({}), dropping: {:?}",
                    MAX_PENDING_FOLDER_COVER_REFRESHES,
                    folder_path.file_name().unwrap_or_default()
                );
                return;
            }
        }

        self.ui_ctx
            .request_repaint_after(FOLDER_COVER_REFRESH_DEBOUNCE + Duration::from_millis(500));
    }

    pub(super) fn process_pending_folder_cover_refreshes(&mut self) {
        if self.pending_folder_cover_refresh.is_empty() {
            return;
        }

        let now = Instant::now();
        let due_entries = take_due_debounced_paths(&mut self.pending_folder_cover_refresh, now);

        if !due_entries.is_empty() {
            self.ui_ctx.request_repaint();
        }

        for (folder_path, scan) in due_entries {
            // After a metadata failure wait for the resolver before composing.
            // A real file change starts a fresh retry budget.
            let waiting = self
                .cache_manager
                .waiting_for_folder_preview_source(&folder_path);
            if waiting && scan == CoverScan::Discover {
                self.cache_manager
                    .require_folder_preview_validation(&folder_path);
            }
            if (!waiting || scan == CoverScan::Discover)
                && self.cache_manager.has_folder_preview(&folder_path)
            {
                // Keep the current composed preview visible during the write burst.
                // When the folder goes quiet, re-compose in the background and
                // swap the texture only when the new pixels are ready.
                self.request_folder_preview_refresh_preserving_current(folder_path.clone());
            }
            let _ = self.cover_worker_sender.send(folder_path, scan);
        }

        if let Some(earliest) = self
            .pending_folder_cover_refresh
            .iter()
            .map(|(_, t, _)| *t)
            .min()
        {
            if let Some(wait) = earliest.checked_duration_since(now) {
                self.ui_ctx
                    .request_repaint_after(wait + Duration::from_millis(50));
            }
        }
    }
}

mod folder_mtime;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_cover_refresh_upsert_updates_existing_deadline() {
        let path = PathBuf::from(r"C:\Temp\Dest");
        let first_due = Instant::now() + Duration::from_millis(250);
        let second_due = first_due + Duration::from_secs(2);
        let mut entries = Vec::new();

        assert_eq!(
            upsert_debounced_path(&mut entries, &path, first_due, 8, CoverScan::Discover),
            DebounceQueueAction::Inserted
        );
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, path);
        assert_eq!(entries[0].1, first_due);

        let same_path = entries[0].0.clone();

        assert_eq!(
            upsert_debounced_path(&mut entries, &same_path, second_due, 8, CoverScan::Discover),
            DebounceQueueAction::Updated
        );
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].1, second_due);
    }

    #[test]
    fn folder_preview_retries_cannot_starve_cover_discovery() {
        let mut entries = Vec::new();
        let path = Path::new("folder");
        let due = Instant::now() + FOLDER_COVER_REFRESH_DEBOUNCE;
        for offset in 0..4 {
            upsert_debounced_path(
                &mut entries,
                path,
                due + Duration::from_millis(offset * 750),
                1,
                CoverScan::Validate,
            );
        }
        assert_eq!(
            take_due_debounced_paths(&mut entries, due),
            [(path.to_owned(), CoverScan::Validate)]
        );
        assert!(entries.is_empty());
    }

    #[test]
    fn folder_preview_file_change_upgrades_a_retry_and_survives_later_retries() {
        let mut entries = Vec::new();
        let path = Path::new("folder");
        let now = Instant::now();
        let due = now + FOLDER_COVER_REFRESH_DEBOUNCE;
        upsert_debounced_path(&mut entries, path, now, 1, CoverScan::Validate);
        upsert_debounced_path(&mut entries, path, due, 1, CoverScan::Discover);
        upsert_debounced_path(
            &mut entries,
            path,
            due + FOLDER_COVER_REFRESH_DEBOUNCE,
            1,
            CoverScan::Validate,
        );
        assert!(take_due_debounced_paths(&mut entries, now).is_empty());
        assert_eq!(
            take_due_debounced_paths(&mut entries, due),
            [(path.to_owned(), CoverScan::Discover)]
        );
    }

    #[test]
    fn folder_cover_refresh_upsert_drops_when_queue_is_full() {
        let now = Instant::now();
        let mut entries = vec![(PathBuf::from("one"), now, CoverScan::Validate)];

        assert_eq!(
            upsert_debounced_path(
                &mut entries,
                Path::new("two"),
                now + Duration::from_secs(1),
                1,
                CoverScan::Discover,
            ),
            DebounceQueueAction::Dropped
        );
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, PathBuf::from("one"));
    }

    #[test]
    fn folder_cover_refresh_take_due_paths_retains_future_entries() {
        let now = Instant::now();
        let due_path = PathBuf::from(r"C:\Temp\Due");
        let future_path = PathBuf::from(r"C:\Temp\Future");
        let future_due = now + Duration::from_secs(5);
        let mut entries = vec![
            (
                due_path.clone(),
                now - Duration::from_millis(1),
                CoverScan::Discover,
            ),
            (future_path.clone(), future_due, CoverScan::Validate),
        ];

        let due_entries = take_due_debounced_paths(&mut entries, now);

        assert_eq!(due_entries, vec![(due_path, CoverScan::Discover)]);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, future_path);
        assert_eq!(entries[0].1, future_due);
    }

    #[test]
    fn folder_cover_removal_retry_preserves_rescan_and_earliest_deadline() {
        let path = PathBuf::from(r"C:\Temp\Folder");
        let first_due = Instant::now() + Duration::from_secs(2);
        let earlier_due = first_due - Duration::from_secs(1);
        let mut entries = std::collections::BTreeMap::new();

        assert_eq!(
            upsert_pending_folder_cover_removal(&mut entries, &path, first_due, false, 8),
            DebounceQueueAction::Inserted
        );
        assert_eq!(
            upsert_pending_folder_cover_removal(&mut entries, &path, earlier_due, true, 8),
            DebounceQueueAction::Updated
        );

        assert_eq!(entries.get(&path), Some(&(earlier_due, true)));
    }

    #[test]
    fn folder_cover_removal_queue_drops_new_paths_at_cap_but_still_coalesces() {
        let now = Instant::now();
        let first = PathBuf::from(r"C:\Temp\First");
        let second = PathBuf::from(r"C:\Temp\Second");
        let dropped = PathBuf::from(r"C:\Temp\Dropped");
        let mut entries = std::collections::BTreeMap::new();

        assert_eq!(
            upsert_pending_folder_cover_removal(&mut entries, &first, now, false, 2),
            DebounceQueueAction::Inserted
        );
        assert_eq!(
            upsert_pending_folder_cover_removal(&mut entries, &second, now, false, 2),
            DebounceQueueAction::Inserted
        );
        assert_eq!(
            upsert_pending_folder_cover_removal(&mut entries, &dropped, now, true, 2),
            DebounceQueueAction::Dropped
        );
        assert_eq!(
            upsert_pending_folder_cover_removal(
                &mut entries,
                &first,
                now - Duration::from_millis(1),
                true,
                2,
            ),
            DebounceQueueAction::Updated
        );
        assert_eq!(entries.len(), 2);
        assert!(!entries.contains_key(&dropped));
        assert_eq!(
            entries.get(&first),
            Some(&(now - Duration::from_millis(1), true))
        );
    }

    #[test]
    fn folder_cover_removal_runner_obeys_attempt_and_time_budgets() {
        let now = Instant::now();
        let deadline = now + Duration::from_millis(2);
        let mut entries = std::collections::BTreeMap::new();
        for name in ["A", "B", "C", "D"] {
            entries.insert(PathBuf::from(name), (now, false));
        }

        let clock_values = [
            now,
            now + Duration::from_millis(1),
            now + Duration::from_millis(2),
        ];
        let mut clock_index = 0;
        let attempts = run_folder_cover_removals_with_budget(
            &mut entries,
            Some(now),
            3,
            deadline,
            || {
                let value = clock_values[clock_index];
                clock_index += 1;
                value
            },
            |_, _| None,
        );

        assert_eq!(attempts, 2);
        assert_eq!(entries.len(), 2);

        let attempts = run_folder_cover_removals_with_budget(
            &mut entries,
            Some(now),
            1,
            now + Duration::from_secs(1),
            || now,
            |_, _| None,
        );
        assert_eq!(attempts, 1);
        assert_eq!(entries.len(), 1);
    }
}
