use crate::app::state::ImageViewerApp;
#[cfg(feature = "notify-watcher")]
use notify::event::{ModifyKind, RenameMode};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[cfg(feature = "notify-watcher")]
fn may_change_folder_totals(kind: notify::EventKind) -> bool {
    use notify::event::MetadataKind;
    // Keep ambiguous modifications, writes, permissions and close-after-write
    // events: they may be the only evidence of a changed or newly visible file.
    !matches!(
        kind,
        notify::EventKind::Modify(ModifyKind::Metadata(MetadataKind::AccessTime))
            | notify::EventKind::Access(notify::event::AccessKind::Read)
    )
}

fn should_preserve_onedrive_media_thumbnail(path: &std::path::Path) -> bool {
    if !crate::infrastructure::onedrive::is_cloud_sync_path(path) {
        return false;
    }

    path.extension()
        .and_then(|e| e.to_str())
        .map(crate::infrastructure::windows::is_media_extension)
        .unwrap_or(false)
}

#[cfg(feature = "notify-watcher")]
fn watcher_path_matches_current_folder(path: &std::path::Path, current_path_norm: &str) -> bool {
    let cleaned = ImageViewerApp::clean_path(path);
    ImageViewerApp::normalize_for_match(&cleaned) == current_path_norm
}

#[cfg(feature = "notify-watcher")]
fn notify_event_removes_current_folder(event: &notify::Event, current_path_norm: &str) -> bool {
    match &event.kind {
        notify::EventKind::Remove(_) => event
            .paths
            .iter()
            .any(|path| watcher_path_matches_current_folder(path, current_path_norm)),
        notify::EventKind::Modify(ModifyKind::Name(rename_mode)) => match rename_mode {
            RenameMode::From => event
                .paths
                .first()
                .is_some_and(|path| watcher_path_matches_current_folder(path, current_path_norm)),
            RenameMode::Both | RenameMode::Any => {
                let old_matches = event.paths.first().is_some_and(|path| {
                    watcher_path_matches_current_folder(path, current_path_norm)
                });
                let new_matches = event.paths.get(1).is_some_and(|path| {
                    watcher_path_matches_current_folder(path, current_path_norm)
                });
                old_matches && !new_matches
            }
            RenameMode::To | RenameMode::Other => false,
        },
        _ => false,
    }
}

#[cfg(feature = "notify-watcher")]
fn watcher_path_is_inside_current_folder(path: &std::path::Path, current_path_norm: &str) -> bool {
    let cleaned = ImageViewerApp::clean_path(path);
    let cleaned_norm = ImageViewerApp::normalize_for_match(&cleaned);
    let current_prefix = format!("{}\\", current_path_norm.trim_end_matches(['\\', '/']));
    cleaned_norm.starts_with(&current_prefix)
}

#[cfg(feature = "notify-watcher")]
fn notify_error_implies_current_folder_removed(
    error: &notify::Error,
    current_path_norm: &str,
) -> bool {
    error
        .paths
        .iter()
        .any(|path| watcher_path_matches_current_folder(path, current_path_norm))
        || (error.paths.is_empty() && matches!(error.kind, notify::ErrorKind::PathNotFound))
}

#[cfg(feature = "notify-watcher")]
fn notify_event_is_name_change(event: &notify::Event) -> bool {
    matches!(
        event.kind,
        notify::EventKind::Modify(ModifyKind::Name(
            RenameMode::Any
                | RenameMode::Both
                | RenameMode::From
                | RenameMode::To
                | RenameMode::Other
        ))
    )
}

impl ImageViewerApp {
    #[cfg(feature = "notify-watcher")]
    pub(super) fn defer_watcher_events_while_hidden(&mut self) {
        const MAX_EVENTS_PER_TICK: usize = 128;
        const MAX_DEFERRED_FS_EVENTS: usize = 2048;
        for _ in 0..MAX_EVENTS_PER_TICK {
            match self.fs_event_receiver.try_recv() {
                Ok(mut event) => {
                    if self.absorb_engine_remove_event(&mut event) {
                        continue;
                    }
                    if self.deferred_fs_events.len() >= MAX_DEFERRED_FS_EVENTS {
                        if self
                            .deferred_fs_events
                            .pop_front()
                            .is_some_and(|dropped| dropped.overflow)
                        {
                            event.overflow = true;
                        }
                        self.pending_auto_reload = true;
                        event.overflow = true;
                    }
                    self.deferred_fs_events.push_back(event);
                }
                Err(_) => break,
            }
        }
    }

    #[cfg(feature = "notify-watcher")]
    fn navigate_after_current_folder_removed_by_notify(&mut self, reason: &str) {
        log::warn!("{}: {}", reason, self.navigation_state.current_path);
        self.pending_auto_reload = false;
        self.skip_next_auto_reload = false;
        self.drain_pending_notify_events_after_folder_vanished();
        self.navigate_to_nearest_valid_ancestor();
    }

    #[cfg(feature = "notify-watcher")]
    pub(super) fn process_legacy_notify_events(
        &mut self,
        current_path_norm: &str,
        internal_cache_root_norm: Option<&str>,
        internal_cache_root_prefix: Option<&str>,
        max_events_individual: usize,
        pending_disk_cache_invalidations: &mut Vec<PathBuf>,
    ) {
        let budget = if self.layout.saved_is_minimized {
            Duration::from_millis(1)
        } else if self.frame_time_peak_ms > 33.33 {
            Duration::from_millis(2)
        } else if self.frame_time_peak_ms > 25.0 {
            Duration::from_millis(3)
        } else {
            Duration::from_millis(5)
        };

        let start = Instant::now();
        let mut processed_events = 0usize;
        let mut has_more_events = false;

        let mut folders_with_changed_contents: HashSet<PathBuf> = HashSet::new();
        let mut metadata_only = HashSet::new();
        let mut paths_to_remove_from_ui: Vec<PathBuf> = Vec::new();
        let mut remove_parents_invalidated: HashSet<PathBuf> = HashSet::new();
        let mut forced_disk_cache_invalidations: Vec<PathBuf> = Vec::new();
        let mut batched_remove_events = 0usize;
        // Build owner/cache lookup only once, and only if a meaningful event arrives.
        let mut timestamp_targets = None;

        if self.file_operation_state.file_ops_in_progress > 0 {
            // Defer events while a file operation is in progress so external
            // changes on unrelated folders are not silently dropped.  Cap the
            // buffer to avoid unbounded growth on pathological workloads.
            const MAX_DEFERRED_FS_EVENTS: usize = 2048;
            while processed_events < max_events_individual {
                match self.fs_event_receiver.try_recv() {
                    Ok(mut event) => {
                        processed_events += 1;
                        if self.absorb_engine_remove_event(&mut event) {
                            continue;
                        }
                        if self.deferred_fs_events.len() >= MAX_DEFERRED_FS_EVENTS
                            && self
                                .deferred_fs_events
                                .pop_front()
                                .is_some_and(|dropped| dropped.overflow)
                        {
                            event.overflow = true;
                        }
                        self.deferred_fs_events.push_back(event);
                    }
                    Err(_) => break,
                }
            }
            if processed_events >= max_events_individual {
                self.ui_ctx.request_repaint();
            }
            return;
        }

        while processed_events < max_events_individual {
            if start.elapsed() >= budget {
                has_more_events = true;
                break;
            }

            let timestamped_event = match self.deferred_fs_events.pop_front() {
                Some(event) => event,
                None => match self.fs_event_receiver.try_recv() {
                    Ok(event) => event,
                    Err(_) => break,
                },
            };
            let received_at = timestamped_event.received_at;
            processed_events += 1;

            // EST-01: coalesced overflow marker — the bounded channel dropped
            // individual events during a sustained storm. Flag a single
            // debounced reload scoped to the current folder instead of
            // processing the synthetic marker.
            if timestamped_event.overflow {
                let current = PathBuf::from(&self.navigation_state.current_path);
                self.queue_folder_timestamp_refresh(
                    &current,
                    crate::app::folder_timestamp_state::RefreshReason::Watcher,
                );
                self.directory_dirty_registry.mark_dirty(&current);
                let inactive_path = self
                    .dual_panel_inactive_state
                    .as_ref()
                    .map(|snapshot| PathBuf::from(&snapshot.path));
                if let Some(path) = inactive_path.as_ref() {
                    self.queue_folder_timestamp_refresh(
                        path,
                        crate::app::folder_timestamp_state::RefreshReason::Watcher,
                    );
                    self.directory_dirty_registry.mark_dirty(path);
                    self.watcher_overflow_reload_inactive_for = Some(path.clone());
                }
                self.invalidate_all_inactive_panel_tab_snapshots();
                self.watcher_overflow_reload_for = Some(current);
                continue;
            }

            match timestamped_event.result {
                Ok(evt) => {
                    if !matches!(evt.kind, notify::EventKind::Access(_)) {
                        let paths: Vec<_> = evt
                            .paths
                            .iter()
                            .filter(|path| {
                                !self.should_ignore_watcher_path(
                                    path,
                                    internal_cache_root_norm,
                                    internal_cache_root_prefix,
                                )
                            })
                            .cloned()
                            .collect();
                        if !paths.is_empty() {
                            let targets = timestamp_targets
                                .get_or_insert_with(|| self.folder_timestamp_targets());
                            self.queue_folder_timestamp_changes(&paths, targets);
                        }
                    }
                    let mut meaningful_change = false;
                    let mut needs_reload = false;
                    let current_folder_removed =
                        notify_event_removes_current_folder(&evt, current_path_norm);
                    let is_name_change = notify_event_is_name_change(&evt);
                    let is_modify_event = matches!(evt.kind, notify::EventKind::Modify(_));

                    if matches!(evt.kind, notify::EventKind::Remove(_)) {
                        if !current_folder_removed
                            && self.file_operation_state.file_ops_in_progress == 0
                            && evt.paths.iter().any(|path| {
                                !self.should_ignore_watcher_path(
                                    path,
                                    internal_cache_root_norm,
                                    internal_cache_root_prefix,
                                ) && watcher_path_is_inside_current_folder(path, current_path_norm)
                            })
                        {
                            self.request_current_folder_liveness_probe_reloading_if_alive(
                                "remove event inside current folder",
                            );
                            self.ui_ctx.request_repaint();
                            return;
                        }

                        batched_remove_events += 1;

                        for path in &evt.paths {
                            if self.should_ignore_watcher_path(
                                path,
                                internal_cache_root_norm,
                                internal_cache_root_prefix,
                            ) {
                                continue;
                            }
                            meaningful_change = true;

                            let cleaned = Self::clean_path(path);

                            // Skip watcher REMOVE events for app-initiated deletions.
                            // The file-op handler already performed cache/UI cleanup;
                            // reprocessing here only adds redundant invalidation work.
                            if self.file_operation_state.file_ops_in_progress > 0
                                && self
                                    .file_operation_state
                                    .pending_deletions
                                    .contains_key(&cleaned)
                            {
                                #[cfg(debug_assertions)]
                                log::trace!(
                                    "[FS-WATCH-LEGACY] Skipping app-initiated REMOVE: {:?}",
                                    cleaned.file_name().unwrap_or_default()
                                );
                                continue;
                            }

                            self.register_changed_folder_for_path(
                                &cleaned,
                                &mut folders_with_changed_contents,
                            );
                            if let Some(parent) = cleaned.parent() {
                                let parent_buf = parent.to_path_buf();
                                // Deduplicate: invalidate each parent only once.
                                if remove_parents_invalidated.insert(parent_buf) {
                                    self.invalidate_directory_listing_caches(parent);
                                }

                                let parent_norm = Self::normalize_for_match(parent);
                                if parent_norm == current_path_norm {
                                    paths_to_remove_from_ui.push(cleaned.clone());
                                }
                            }
                            self.directory_cache.invalidate_children(&cleaned);
                            // Drop the cached FileEntry row so tag views do not
                            // surface a deleted file on the next selection.
                            self.app_state_db.invalidate_cached_file_entry(&cleaned);
                            #[cfg(debug_assertions)]
                            log::trace!(
                                "[FS-WATCH-LEGACY] REMOVE: {:?}",
                                path.file_name().unwrap_or_default()
                            );
                            pending_disk_cache_invalidations.push(cleaned.clone());
                        }

                        if current_folder_removed {
                            let affected_folders: Vec<PathBuf> = evt
                                .paths
                                .iter()
                                .map(|path| Self::clean_path(path))
                                .filter_map(|path| path.parent().map(|parent| parent.to_path_buf()))
                                .collect();
                            let affected_refs: Vec<&PathBuf> = affected_folders.iter().collect();
                            self.reload_inactive_panel_if_matches(&affected_refs);
                            self.navigate_after_current_folder_removed_by_notify(
                                "[FS-WATCH-LEGACY] Current folder was removed externally",
                            );
                            return;
                        }
                    }

                    if matches!(evt.kind, notify::EventKind::Create(_)) {
                        for path in &evt.paths {
                            if self.should_ignore_watcher_path(
                                path,
                                internal_cache_root_norm,
                                internal_cache_root_prefix,
                            ) {
                                continue;
                            }

                            meaningful_change = true;
                            let cleaned = Self::clean_path(path);
                            crate::infrastructure::windows::file_flags::mark_recent_write_activity_at(
                                &cleaned,
                                received_at,
                            );
                            self.register_changed_folder_for_path(
                                &cleaned,
                                &mut folders_with_changed_contents,
                            );

                            if let Some(parent) = cleaned.parent() {
                                self.invalidate_directory_listing_caches(parent);

                                let parent_norm = Self::normalize_for_match(parent);
                                if parent_norm == current_path_norm
                                    // Files created by an app-initiated move/copy
                                    // that just completed are already handled by the
                                    // completion handler (view reload + thumbnail
                                    // cache remap). Adding them incrementally here
                                    // would pop the just-remapped texture caches and
                                    // cancel in-flight thumbnail requests, leaving
                                    // the destination panel without thumbnails.
                                    && !crate::infrastructure::windows::file_flags::covers_completed_write(
                                        &cleaned,
                                    )
                                    && !self.try_add_created_path_to_ui(&cleaned)
                                {
                                    needs_reload = true;
                                }
                            }

                            pending_disk_cache_invalidations.push(cleaned.clone());
                        }
                    }

                    if is_name_change && evt.paths.len() >= 2 {
                        let old_path = &evt.paths[0];
                        let new_path = &evt.paths[1];

                        let ignore_old = self.should_ignore_watcher_path(
                            old_path,
                            internal_cache_root_norm,
                            internal_cache_root_prefix,
                        );
                        let ignore_new = self.should_ignore_watcher_path(
                            new_path,
                            internal_cache_root_norm,
                            internal_cache_root_prefix,
                        );

                        if !(ignore_old && ignore_new) {
                            meaningful_change = true;

                            let cleaned_old = Self::clean_path(old_path);
                            let cleaned_new = Self::clean_path(new_path);
                            crate::infrastructure::windows::file_flags::mark_recent_write_activity_at(
                                &cleaned_new,
                                received_at,
                            );
                            self.register_changed_folder_for_path(
                                &cleaned_old,
                                &mut folders_with_changed_contents,
                            );
                            self.register_changed_folder_for_path(
                                &cleaned_new,
                                &mut folders_with_changed_contents,
                            );
                            self.apply_rename_to_inactive_panel_if_affected(
                                &cleaned_old,
                                &cleaned_new,
                            );

                            pending_disk_cache_invalidations.push(cleaned_old.clone());
                            pending_disk_cache_invalidations.push(cleaned_new.clone());
                            // Tag views cache FileEntry rows by path; a rename
                            // leaves a stale row under the old name and a missing
                            // row under the new name. Move the cached row so the
                            // new path receives the old metadata (size, mtime, etc.)
                            // and the new stat on next tag load refreshes it.
                            self.app_state_db
                                .rename_cached_file_entry(&cleaned_old, &cleaned_new);
                            self.move_tag_assignments_for_path(&cleaned_old, &cleaned_new);
                            self.remap_auto_tag_rule_folders(&cleaned_old, &cleaned_new);
                            self.reload_visible_tag_views();

                            if let Some(parent) = cleaned_old.parent() {
                                self.invalidate_directory_listing_caches(parent);
                            }
                            if let Some(parent) = cleaned_new.parent() {
                                self.invalidate_directory_listing_caches(parent);
                            }

                            let old_in_current = cleaned_old
                                .parent()
                                .map(|parent| {
                                    Self::normalize_for_match(parent) == current_path_norm
                                })
                                .unwrap_or(false);
                            let new_in_current = cleaned_new
                                .parent()
                                .map(|parent| {
                                    Self::normalize_for_match(parent) == current_path_norm
                                })
                                .unwrap_or(false);

                            if (old_in_current || new_in_current)
                                && !self.try_apply_rename_to_ui(&cleaned_old, &cleaned_new)
                            {
                                needs_reload = true;
                            }

                            if current_folder_removed {
                                let mut affected_folders =
                                    vec![cleaned_old.clone(), cleaned_new.clone()];
                                if let Some(parent) = cleaned_old.parent() {
                                    affected_folders.push(parent.to_path_buf());
                                }
                                if let Some(parent) = cleaned_new.parent() {
                                    affected_folders.push(parent.to_path_buf());
                                }
                                let affected_refs: Vec<&PathBuf> =
                                    affected_folders.iter().collect();
                                self.reload_inactive_panel_if_matches(&affected_refs);
                                self.navigate_after_current_folder_removed_by_notify(
                                    "[FS-WATCH-LEGACY] Current folder was renamed or moved externally",
                                );
                                return;
                            }
                        }
                    }

                    if is_name_change {
                        let affected_folders: Vec<PathBuf> = evt
                            .paths
                            .iter()
                            .filter(|path| {
                                !self.should_ignore_watcher_path(
                                    path,
                                    internal_cache_root_norm,
                                    internal_cache_root_prefix,
                                )
                            })
                            .map(|path| Self::clean_path(path))
                            .filter_map(|path| path.parent().map(|parent| parent.to_path_buf()))
                            .collect();

                        if !affected_folders.is_empty() {
                            for folder in &affected_folders {
                                self.invalidate_directory_listing_caches(folder);
                            }

                            if affected_folders.iter().any(|folder| {
                                Self::normalize_for_match(folder) == current_path_norm
                            }) {
                                needs_reload = true;
                            }

                            let affected_refs: Vec<&PathBuf> = affected_folders.iter().collect();
                            self.reload_inactive_panel_if_matches(&affected_refs);
                        }
                    }

                    if current_folder_removed && is_name_change {
                        let affected_folders: Vec<PathBuf> = evt
                            .paths
                            .iter()
                            .map(|path| Self::clean_path(path))
                            .filter_map(|path| path.parent().map(|parent| parent.to_path_buf()))
                            .collect();
                        let affected_refs: Vec<&PathBuf> = affected_folders.iter().collect();
                        self.reload_inactive_panel_if_matches(&affected_refs);
                        self.navigate_after_current_folder_removed_by_notify(
                            "[FS-WATCH-LEGACY] Current folder was renamed or moved externally",
                        );
                        return;
                    }

                    for path in &evt.paths {
                        if self.should_ignore_watcher_path(
                            path,
                            internal_cache_root_norm,
                            internal_cache_root_prefix,
                        ) {
                            // Never reloaded (see `app_data_changes`), but a
                            // file shown there still gets its size re-read.
                            if is_modify_event
                                && !is_name_change
                                && super::app_data_changes::current_folder_is_app_data(
                                    current_path_norm,
                                    internal_cache_root_norm,
                                    internal_cache_root_prefix,
                                )
                                && path.parent().is_some_and(|parent| {
                                    Self::normalize_for_match(parent) == current_path_norm
                                })
                            {
                                self.note_app_data_file_change(&Self::clean_path(path));
                            }
                            continue;
                        }

                        if matches!(evt.kind, notify::EventKind::Remove(_)) {
                            let cleaned = Self::clean_path(path);
                            if self.file_operation_state.file_ops_in_progress > 0
                                && self
                                    .file_operation_state
                                    .pending_deletions
                                    .contains_key(&cleaned)
                            {
                                continue;
                            }
                        }

                        meaningful_change = true;

                        if matches!(evt.kind, notify::EventKind::Create(_)) {
                            continue;
                        }
                        if is_name_change {
                            continue;
                        }

                        if let Some(parent) = path.parent() {
                            let parent_norm = Self::normalize_for_match(parent);
                            if parent_norm == current_path_norm {
                                let cleaned = Self::clean_path(path);
                                let is_known_dir = self.is_known_directory_path(&cleaned);
                                if let Some(cache_parent) = cleaned.parent() {
                                    self.directory_cache.invalidate(&cache_parent.to_path_buf());
                                }
                                #[cfg(debug_assertions)]
                                log::trace!(
                                    "[FS] Direct subfolder modified: {:?}",
                                    cleaned.file_name()
                                );
                                if !(is_modify_event && !is_name_change && !is_known_dir) {
                                    // PERF FIX (M-6): Defer SQLite writer lock to background
                                    // instead of blocking UI thread during watcher events.
                                    pending_disk_cache_invalidations.push(cleaned);
                                }
                            }
                        }

                        if let Some(parent) = path.parent() {
                            if let Some(grandparent) = parent.parent() {
                                let grandparent_norm = Self::normalize_for_match(grandparent);
                                if grandparent_norm == current_path_norm {
                                    let cleaned_parent = Self::clean_path(parent);
                                    if let Some(cache_parent) = cleaned_parent.parent() {
                                        self.directory_cache
                                            .invalidate(&cache_parent.to_path_buf());
                                    }
                                    #[cfg(debug_assertions)]
                                    log::trace!(
                                        "[FS] File in subfolder modified, invalidating: {:?}",
                                        cleaned_parent.file_name()
                                    );
                                    // PERF FIX (M-6): Defer SQLite writer lock to background.
                                    pending_disk_cache_invalidations.push(cleaned_parent);
                                }
                            }
                        }

                        let cleaned = Self::clean_path(path);
                        self.refresh_cached_sync_status_for_path(&cleaned);
                        crate::infrastructure::windows::file_flags::mark_recent_write_activity_at(
                            &cleaned,
                            received_at,
                        );
                        self.register_changed_folder_for_path(
                            &cleaned,
                            if may_change_folder_totals(evt.kind) {
                                &mut folders_with_changed_contents
                            } else {
                                &mut metadata_only
                            },
                        );
                        let preserve_media_thumb =
                            should_preserve_onedrive_media_thumbnail(&cleaned);
                        // FIX: Don't pop texture cache for files still being written
                        // (active copy/download). The thumbnail was just extracted and
                        // is still valid. Popping it causes the thumbnail to disappear
                        // until the copy finishes and a new one is extracted.
                        let is_unsafe =
                            crate::infrastructure::windows::file_flags::is_file_unsafe_to_read_fast(
                                &cleaned,
                            );
                        let direct_current_file_modify = is_modify_event
                            && !is_name_change
                            && !self.is_known_directory_path(&cleaned)
                            && cleaned.parent().is_some_and(|parent| {
                                Self::normalize_for_match(parent) == current_path_norm
                            });
                        if direct_current_file_modify {
                            if is_unsafe {
                                crate::app::live_file_size::invalidate_live_file_size(
                                    &cleaned,
                                    &mut self.live_file_size_cache,
                                    &mut self.live_file_size_loading,
                                );
                                pending_disk_cache_invalidations.push(cleaned.clone());
                            } else {
                                self.invalidate_changed_path_preview_state(&cleaned);
                                forced_disk_cache_invalidations.push(cleaned.clone());
                                needs_reload = true;
                            }
                        }
                        if !preserve_media_thumb && !is_unsafe {
                            self.cache_manager.texture_cache.pop(&cleaned);
                        }
                        self.cache_manager.failed_thumbnails.pop(&cleaned);

                        // DON'T clear failure cache for files still being written
                        // (active downloads).
                        // Uses _fast variant to avoid blocking UI thread.
                        if !is_unsafe {
                            crate::workers::thumbnail::clear_failure_cache(&cleaned);
                        }
                    }

                    if meaningful_change && needs_reload {
                        self.request_watcher_auto_reload();
                    }
                }
                Err(err) => {
                    #[cfg(debug_assertions)]
                    log::warn!("Erro de watch: {:?}", err);

                    if notify_error_implies_current_folder_removed(&err, current_path_norm) {
                        let current_path = PathBuf::from(&self.navigation_state.current_path);
                        if let Some(parent) = current_path.parent() {
                            let parent_path = parent.to_path_buf();
                            self.reload_inactive_panel_if_matches(&[&parent_path]);
                        }
                        self.navigate_after_current_folder_removed_by_notify(
                            "[FS-WATCH-LEGACY] Watcher reported missing current folder",
                        );
                        return;
                    }
                }
            }
        }

        self.remove_deleted_paths_from_navigation_history(&paths_to_remove_from_ui);

        // Batch-remove all paths from the current folder in a single O(n)
        // retain pass instead of one O(n) pass per notify event.
        if !paths_to_remove_from_ui.is_empty()
            && self.batch_remove_deleted_paths_from_ui(&paths_to_remove_from_ui)
        {
            #[cfg(debug_assertions)]
            log::debug!(
                "[FS-WATCH-LEGACY] SMART DELETE: Batch-removed {} path(s) from UI",
                paths_to_remove_from_ui.len()
            );
            self.skip_next_auto_reload = true;
        }
        if !paths_to_remove_from_ui.is_empty() {
            self.clear_tag_assignments_for_paths(&paths_to_remove_from_ui);
        }

        let unbatched_events = processed_events.saturating_sub(batched_remove_events);
        if processed_events >= max_events_individual && unbatched_events >= max_events_individual {
            has_more_events = true;
            log::warn!(
                "[FS-WATCH-LEGACY] Event flood detected (processed {} unbatched / {} total in one frame). Triggering full reload.",
                unbatched_events,
                processed_events
            );
            self.directory_cache.clear();
            if !crate::domain::special_paths::is_virtual_path(&self.navigation_state.current_path) {
                let current_path = PathBuf::from(&self.navigation_state.current_path);
                self.invalidate_folder_size_cache(current_path.as_path());
                self.request_watcher_auto_reload();
            }
        } else if processed_events >= max_events_individual {
            has_more_events = true;
        }

        self.invalidate_watched_folder_sizes(&folders_with_changed_contents);
        folders_with_changed_contents.extend(metadata_only);
        for folder_path in &folders_with_changed_contents {
            self.sidebar_tree.clear_children(folder_path);
        }

        if !folders_with_changed_contents.is_empty() {
            let affected_refs: Vec<&PathBuf> = folders_with_changed_contents.iter().collect();
            self.reload_inactive_panel_if_matches(&affected_refs);
            self.apply_folder_content_change_invalidations(
                folders_with_changed_contents,
                pending_disk_cache_invalidations,
            );
        }

        self.enqueue_disk_cache_invalidations_forced(forced_disk_cache_invalidations);

        if has_more_events {
            self.ui_ctx.request_repaint();
        }
    }
}

#[cfg(all(test, feature = "notify-watcher"))]
mod tests {
    use super::*;
    use notify::event::{ModifyKind, RemoveKind, RenameMode};
    use notify::{Event, EventKind};
    use std::path::{Path, PathBuf};

    fn normalized(path: &str) -> String {
        ImageViewerApp::normalize_for_match(Path::new(path))
    }

    #[test]
    fn reads_and_access_timestamps_do_not_invalidate_totals_but_writes_do() {
        use notify::event::{AccessKind, DataChange, MetadataKind};
        assert!(!may_change_folder_totals(EventKind::Access(
            AccessKind::Read
        )));
        assert!(!may_change_folder_totals(EventKind::Modify(
            ModifyKind::Metadata(MetadataKind::AccessTime)
        )));
        for change in [
            ModifyKind::Any,
            ModifyKind::Data(DataChange::Size),
            ModifyKind::Metadata(MetadataKind::WriteTime),
        ] {
            assert!(may_change_folder_totals(EventKind::Modify(change)));
        }
    }

    #[test]
    fn detects_current_folder_remove_event() {
        let current = normalized(r"C:\Temp\Gone");
        let event = Event::new(EventKind::Remove(RemoveKind::Folder))
            .add_path(PathBuf::from(r"\\?\C:\Temp\Gone"));

        assert!(notify_event_removes_current_folder(&event, &current));
    }

    #[test]
    fn ignores_removed_child_inside_current_folder() {
        let current = normalized(r"C:\Temp\Gone");
        let event = Event::new(EventKind::Remove(RemoveKind::File))
            .add_path(PathBuf::from(r"C:\Temp\Gone\child.txt"));

        assert!(!notify_event_removes_current_folder(&event, &current));
    }

    #[test]
    fn detects_current_folder_renamed_away() {
        let current = normalized(r"C:\Temp\Gone");
        let event = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)))
            .add_path(PathBuf::from(r"C:\Temp\Gone"))
            .add_path(PathBuf::from(r"C:\Temp\Renamed"));

        assert!(notify_event_removes_current_folder(&event, &current));
    }

    #[test]
    fn detects_single_path_current_folder_rename_from_event() {
        let current = normalized(r"C:\Temp\Gone");
        let event = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::From)))
            .add_path(PathBuf::from(r"C:\Temp\Gone"));

        assert!(notify_event_removes_current_folder(&event, &current));
    }

    #[test]
    fn ignores_rename_into_current_folder_path() {
        let current = normalized(r"C:\Temp\Gone");
        let event = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)))
            .add_path(PathBuf::from(r"C:\Temp\Other"))
            .add_path(PathBuf::from(r"C:\Temp\Gone"));

        assert!(!notify_event_removes_current_folder(&event, &current));
    }

    #[test]
    fn treats_current_folder_path_not_found_error_as_removed() {
        let current = normalized(r"C:\Temp\Gone");
        let error = notify::Error::path_not_found();

        assert!(notify_error_implies_current_folder_removed(
            &error, &current
        ));
    }

    #[test]
    fn treats_watcher_error_for_current_folder_as_removed() {
        let current = normalized(r"C:\Temp\Gone");
        let error =
            notify::Error::generic("watch failed").add_path(PathBuf::from(r"\\?\C:\Temp\Gone"));

        assert!(notify_error_implies_current_folder_removed(
            &error, &current
        ));
    }

    #[test]
    fn treats_other_name_modify_event_as_name_change() {
        let event = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Other)))
            .add_path(PathBuf::from(r"C:\Temp\New folder"));

        assert!(notify_event_is_name_change(&event));
    }
}
