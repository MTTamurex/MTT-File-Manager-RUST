use crate::app::state::ImageViewerApp;
use crate::workers::file_operation_worker::FileOperationResult;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Logged once when the disk-cache invalidation channel is first found
/// disconnected. `SendError` on this channel means the receiver (cache worker)
/// is gone — a permanent state — so logging every failed rename/move send would
/// spam the log.
static DISK_CACHE_INVALIDATION_DISCONNECT_LOGGED: AtomicBool = AtomicBool::new(false);

/// Emits a single warning when the disk-cache invalidation channel is
/// disconnected. Paths are intentionally omitted to avoid leaking sensitive
/// filesystem contents; only the operation context and dropped-entry count are
/// recorded. The channel is never retried (a `SendError` is terminal), and the
/// underlying file operation itself is unaffected — only the auxiliary
/// thumbnail/preview disk cache misses this update.
fn warn_disk_cache_invalidation_disconnected(context: &str, dropped_entries: usize) {
    if !DISK_CACHE_INVALIDATION_DISCONNECT_LOGGED.swap(true, Ordering::Relaxed) {
        log::warn!(
            "[CACHE] Disk-cache invalidation channel disconnected during {context}; \
             {dropped_entries} cache entr{} dropped. The file operation completed; \
             only the auxiliary thumbnail cache will not be updated.",
            if dropped_entries == 1 { "y" } else { "ies" }
        );
    }
}

impl ImageViewerApp {
    fn invalidate_miller_column_caches(&mut self, folder: &Path) {
        self.miller_columns.invalidate(folder);
        if let Some(snapshot) = self.dual_panel_inactive_state.as_mut() {
            snapshot.miller_columns.invalidate(folder);
        }
    }

    pub(super) fn process_file_operation_results(
        &mut self,
        current_path_norm: &str,
        ctx: &eframe::egui::Context,
    ) {
        let _timing = crate::infrastructure::diagnostic_logger::navigation_trace::Stage::new(
            "file_operation_results",
        );
        self.poll_deleted_pinned_folders();
        const MAX_FILE_OP_RESULTS_PER_FRAME: usize = 96;
        let budget = if self.frame_time_peak_ms > 33.33 {
            Duration::from_millis(2)
        } else if self.frame_time_peak_ms > 25.0 {
            Duration::from_millis(3)
        } else {
            Duration::from_millis(5)
        };

        let start = Instant::now();
        let mut processed = 0usize;
        let mut has_more = false;

        while processed < MAX_FILE_OP_RESULTS_PER_FRAME {
            if start.elapsed() >= budget {
                has_more = true;
                break;
            }

            let result = self
                .file_operation_state
                .file_op_res_receiver
                .try_recv()
                .ok();
            match result {
                Some(res) => {
                    processed += 1;
                    self.refresh_network_locations_after_operation(&res);
                    match res {
                        FileOperationResult::ShellTransferReturned {
                            parent_folders,
                            clipboard_paste_token,
                            dispatch_failed,
                        } => self.handle_shell_transfer_returned(
                            parent_folders,
                            clipboard_paste_token,
                            dispatch_failed,
                            current_path_norm,
                        ),
                        FileOperationResult::RenameCompleted {
                            path,
                            new_name,
                            parent_folder,
                        } => self.handle_rename_completed(
                            path,
                            new_name,
                            parent_folder,
                            current_path_norm,
                        ),
                        FileOperationResult::RenameBatchProgress {
                            completed,
                            total,
                            current_name,
                        } => self.handle_rename_batch_progress(completed, total, current_name),
                        FileOperationResult::RenameBatchCompleted { count, origin } => {
                            self.handle_rename_batch_completed(count, origin)
                        }
                        FileOperationResult::UndoRecorded(entry) => self.record_undo(entry),
                        FileOperationResult::UndoDeleteCompleted { restored } => {
                            self.finish_undo_delete(restored)
                        }
                        FileOperationResult::UndoNewFolderCompleted => self
                            .notifications
                            .success(rust_i18n::t!("undo.new_folder_completed").to_string()),
                        FileOperationResult::UndoMoveCompleted { count } => {
                            self.notifications.success(
                                rust_i18n::t!("undo.move_completed", count = count).to_string(),
                            )
                        }
                        FileOperationResult::UndoCopyCompleted { count } => {
                            self.notifications.success(
                                rust_i18n::t!("undo.copy_completed", count = count).to_string(),
                            )
                        }
                        FileOperationResult::DriveRenameCompleted {
                            drive_path,
                            new_label,
                        } => self.handle_drive_rename_completed(drive_path, new_label),
                        FileOperationResult::DriveRenameFailed {
                            drive_path,
                            error,
                            cancelled,
                        } => self.handle_drive_rename_failed(drive_path, error, cancelled),
                        FileOperationResult::OperationFailed { message } => {
                            self.notifications.warning(message);
                            self.request_global_search_refresh();
                            self.restore_app_focus();
                        }
                        FileOperationResult::ClipboardMoveFailed { token, message } => {
                            crate::app::file_operation_state::release_pending_clipboard_move(
                                &mut self.file_operation_state.pending_clipboard_move,
                                token,
                            );
                            self.notifications.warning(message);
                            self.restore_app_focus();
                        }
                        FileOperationResult::RecycleBinChanged => self.handle_recycle_bin_changed(),
                        FileOperationResult::RestoreCompleted { parent_folders } => {
                            self.handle_parent_folder_updates(parent_folders, current_path_norm);
                            self.request_global_search_refresh();
                        }
                        FileOperationResult::DeleteProgress {
                            parent_folders,
                            deleted_paths,
                        } => self.handle_delete_progress(
                            parent_folders,
                            deleted_paths,
                            current_path_norm,
                        ),
                        FileOperationResult::DeleteCompleted {
                            parent_folders,
                            deleted_paths,
                        } => {
                            self.handle_delete_completed(
                                parent_folders,
                                deleted_paths,
                                current_path_norm,
                            );
                            self.cleanup_deleted_pinned_folders();
                            self.request_global_search_refresh();
                        }
                        FileOperationResult::CopyCompleted {
                            dest_folder,
                            copied_dests,
                        } => {
                            self.handle_copy_completed(
                                dest_folder,
                                copied_dests,
                                current_path_norm,
                            );
                            self.request_global_search_refresh();
                        }
                        FileOperationResult::ClipboardFileCreated { path } => {
                            self.handle_clipboard_file_created(&path);
                        }
                        FileOperationResult::CompressionCompleted {
                            dest_folder,
                            archive_path,
                        } => {
                            self.handle_compression_completed(
                                dest_folder,
                                archive_path,
                                current_path_norm,
                            );
                            self.request_global_search_refresh();
                        }
                        FileOperationResult::ImageConversionCompleted {
                            dest_folder,
                            converted_path,
                        } => {
                            self.handle_image_conversion_completed(
                                dest_folder,
                                converted_path,
                                current_path_norm,
                            );
                            self.request_global_search_refresh();
                        }
                        FileOperationResult::MoveCompleted {
                            source_folder,
                            dest_folder,
                            source_path,
                            moved_dest,
                        } => {
                            self.handle_move_completed(
                                source_folder,
                                dest_folder,
                                source_path,
                                moved_dest,
                                current_path_norm,
                            );
                            self.cleanup_deleted_pinned_folders();
                            self.request_global_search_refresh();
                        }
                        FileOperationResult::MoveBatchCompleted {
                            source_folders,
                            dest_folder,
                            moved_files,
                            known_moved_pairs,
                            fast_moved_directory,
                            clipboard_paste_token,
                        } => {
                            let current_sequence = self.clipboard.current_sequence();
                            if let (Some(token), Some(pending)) = (
                                clipboard_paste_token,
                                self.file_operation_state.pending_clipboard_move,
                            ) {
                                if pending.token == token {
                                    if pending.clipboard_sequence != current_sequence {
                                        if current_sequence.is_none() {
                                            self.file_operation_state
                                                .pending_clipboard_cleanup_sequence =
                                                pending.clipboard_sequence;
                                        }
                                        crate::app::file_operation_state::complete_pending_clipboard_move(
                                            &mut self.file_operation_state.pending_clipboard_move,
                                            Some(token),
                                            current_sequence,
                                        );
                                    } else if let Some(sequence) = current_sequence {
                                        if !self.clipboard.clear_completed_move(sequence) {
                                            self.file_operation_state
                                                .pending_clipboard_cleanup_sequence =
                                                Some(sequence);
                                        }
                                        crate::app::file_operation_state::complete_pending_clipboard_move(
                                            &mut self.file_operation_state.pending_clipboard_move,
                                            Some(token),
                                            current_sequence,
                                        );
                                    }
                                }
                            }
                            self.handle_move_batch_completed(
                                source_folders,
                                dest_folder,
                                moved_files,
                                known_moved_pairs,
                                fast_moved_directory,
                                current_path_norm,
                            );
                            self.cleanup_deleted_pinned_folders();
                            self.request_global_search_refresh();
                        }
                        FileOperationResult::OrganizerMoveStarted { operation_id, .. } => {
                            self.organizer_state.operation_started(operation_id);
                        }
                        FileOperationResult::OrganizerMoveCompleted {
                            operation_id,
                            rule_id: _,
                            source_folder,
                            dest_folder,
                            source_path,
                            moved_dest,
                            destination_snapshot: _,
                        } => {
                            if !self.organizer_state.operation_finished(operation_id) {
                                continue;
                            }
                            self.handle_move_completed(
                                source_folder,
                                dest_folder,
                                source_path,
                                Some(moved_dest.clone()),
                                current_path_norm,
                            );
                            self.cleanup_deleted_pinned_folders();
                            self.organizer_state.notification_batch.record_moved();
                            self.request_global_search_refresh();
                        }
                        FileOperationResult::OrganizerMoveSkipped {
                            operation_id,
                            rule_id: _,
                            path,
                            conflict_id,
                            ..
                        } => {
                            if !self.organizer_state.operation_finished(operation_id) {
                                continue;
                            }
                            let name = path
                                .file_name()
                                .and_then(|name| name.to_str())
                                .unwrap_or_default();
                            let detail = if conflict_id.is_some() {
                                rust_i18n::t!("organizer.issue_conflict", name = name).to_string()
                            } else {
                                rust_i18n::t!("organizer.issue_skipped", name = name).to_string()
                            };
                            self.organizer_state
                                .notification_batch
                                .record_skipped(detail);
                            if conflict_id.is_some() {
                                if let Err(error) =
                                    self.organizer_state.reload_conflicts(&self.app_state_db)
                                {
                                    self.notifications.warning(error.to_string());
                                }
                            }
                        }
                        FileOperationResult::OrganizerMoveCancelled {
                            operation_id,
                            rule_id: _,
                            path: _,
                        } => {
                            if !self.organizer_state.operation_finished(operation_id) {
                                continue;
                            }
                        }
                        FileOperationResult::OrganizerMoveFailed {
                            operation_id,
                            rule_id: _,
                            path,
                            message,
                        } => {
                            if !self.organizer_state.operation_finished(operation_id) {
                                continue;
                            }
                            let name = path
                                .file_name()
                                .and_then(|name| name.to_str())
                                .unwrap_or_default();
                            self.organizer_state.notification_batch.record_failed(
                                rust_i18n::t!(
                                    "organizer.issue_failed",
                                    name = name,
                                    reason = message,
                                )
                                .to_string(),
                            );
                        }
                        FileOperationResult::OrganizerOperationRecovered { operation_id } => {
                            if !self.organizer_state.operation_finished(operation_id) {
                                continue;
                            }
                            if let Err(error) =
                                self.organizer_state.reload_conflicts(&self.app_state_db)
                            {
                                self.notifications.warning(error.to_string());
                            }
                            self.handle_file_operation_finished(true);
                            self.request_global_search_refresh();
                        }
                        FileOperationResult::CleanupDeleteCompleted {
                            deleted_paths,
                            already_gone,
                            failed,
                            partial_remaining,
                            freed_bytes,
                            permanent,
                            aborted,
                        } => {
                            self.handle_cleanup_delete_completed(
                                crate::app::operations::cleanup_ops::CleanupRunResult {
                                    deleted_count: deleted_paths.len(),
                                    failed,
                                    freed_bytes,
                                    permanent,
                                    aborted,
                                },
                            );
                            // Same refresh as a regular delete: active and
                            // inactive panels, tabs, history and caches.
                            // Items already gone are refreshed too.
                            let mut removed_paths = deleted_paths;
                            removed_paths.extend(already_gone);
                            let affected_folders =
                                crate::app::operations::cleanup_ops::cleanup_affected_folders(
                                    &removed_paths,
                                    &partial_remaining,
                                );
                            if !affected_folders.is_empty() {
                                self.handle_delete_completed(
                                    affected_folders,
                                    removed_paths,
                                    current_path_norm,
                                );
                                self.request_global_search_refresh();
                            }
                        }
                        FileOperationResult::Finished => self.handle_file_operation_finished(true),
                        FileOperationResult::FinishedNoRefresh => {
                            self.handle_file_operation_finished(false)
                        }
                    }
                }
                None => break,
            }
        }

        if processed >= MAX_FILE_OP_RESULTS_PER_FRAME {
            has_more = true;
        }

        if has_more {
            ctx.request_repaint();
        }
    }

    pub(super) fn process_organizer_events(&mut self, current_path_norm: &str) {
        self.organizer_state
            .reload_history_if_dirty(&self.app_state_db);
        while let Ok(preview) = self.organizer_state.preview_receiver.try_recv() {
            self.organizer_state.finish_preview(preview.rule_id);
            self.notifications.info(format!(
                "{}: {}",
                rust_i18n::t!("organizer.preview_result"),
                preview.count
            ));
        }

        while let Ok(event) = self.organizer_state.manager.try_recv_event() {
            match event {
                crate::infrastructure::organizer::OrganizerEvent::CommandResult {
                    command_id,
                    result,
                } => {
                    let conflict_rename = match &result {
                        Ok(crate::infrastructure::organizer::OrganizerCommandResult::ConflictResolved {
                            old_path,
                            new_path,
                            ..
                        }) => Some((old_path.clone(), new_path.clone())),
                        _ => None,
                    };
                    let conflict_result = conflict_rename.is_some()
                        || matches!(
                            &result,
                            Ok(crate::infrastructure::organizer::OrganizerCommandResult::ConflictCancelled { .. })
                        );
                    let conflict_cancelled = matches!(
                        &result,
                        Ok(crate::infrastructure::organizer::OrganizerCommandResult::ConflictCancelled { .. })
                    );
                    match result {
                        Ok(result) => self.organizer_state.command_succeeded(command_id, &result),
                        Err(error) => {
                            let conflict_failed = self.organizer_state.command_failed(command_id);
                            self.notifications.warning(error.to_string());
                            if conflict_failed {
                                if let Err(reload_error) =
                                    self.organizer_state.reload_conflicts(&self.app_state_db)
                                {
                                    self.notifications.warning(reload_error.to_string());
                                }
                            }
                        }
                    }
                    if let Some((old_path, new_path)) = conflict_rename {
                        if let (Some(parent), Some(new_name)) = (
                            new_path.parent().map(Path::to_path_buf),
                            new_path
                                .file_name()
                                .map(|name| name.to_string_lossy().into_owned()),
                        ) {
                            self.handle_rename_completed(
                                old_path,
                                new_name,
                                parent,
                                current_path_norm,
                            );
                        }
                    }
                    if conflict_result {
                        if let Err(error) =
                            self.organizer_state.reload_conflicts(&self.app_state_db)
                        {
                            self.notifications.warning(error.to_string());
                        }
                        let message = if conflict_cancelled {
                            rust_i18n::t!("organizer.conflict_cancelled")
                        } else {
                            rust_i18n::t!("organizer.conflict_resolved")
                        };
                        self.notifications.success(message.to_string());
                    }
                }
                crate::infrastructure::organizer::OrganizerEvent::Status { rule_id, status } => {
                    self.organizer_state.set_rule_status(rule_id, status);
                }
                crate::infrastructure::organizer::OrganizerEvent::OperationQueued { .. } => {
                    self.organizer_state.history_state.mark_dirty();
                }
                crate::infrastructure::organizer::OrganizerEvent::OperationSkipped {
                    path,
                    conflict_id,
                    ..
                } => {
                    self.organizer_state.history_state.mark_dirty();
                    let name = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or_default();
                    let detail = if conflict_id.is_some() {
                        rust_i18n::t!("organizer.issue_conflict", name = name).to_string()
                    } else {
                        rust_i18n::t!("organizer.issue_skipped", name = name).to_string()
                    };
                    self.organizer_state
                        .notification_batch
                        .record_skipped(detail);
                    if conflict_id.is_some() {
                        if let Err(error) =
                            self.organizer_state.reload_conflicts(&self.app_state_db)
                        {
                            self.notifications.warning(error.to_string());
                        }
                    }
                }
                crate::infrastructure::organizer::OrganizerEvent::OperationFailed {
                    path,
                    message,
                    ..
                } => {
                    self.organizer_state.history_state.mark_dirty();
                    let name = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or_default();
                    self.organizer_state.notification_batch.record_failed(
                        rust_i18n::t!("organizer.issue_failed", name = name, reason = message,)
                            .to_string(),
                    );
                }
                crate::infrastructure::organizer::OrganizerEvent::Error { message } => {
                    self.organizer_state.notification_batch.record_failed(
                        rust_i18n::t!("organizer.issue_error", reason = message).to_string(),
                    );
                }
            }
        }
        self.organizer_state
            .reload_history_if_dirty(&self.app_state_db);
    }

    pub(super) fn flush_organizer_notification_summary(&mut self) {
        let Some(summary) = self
            .organizer_state
            .notification_batch
            .take_if_idle(Instant::now())
        else {
            return;
        };

        if summary.skipped == 0 && summary.failed == 0 {
            self.notifications.success(
                rust_i18n::t!("organizer.summary_success", count = summary.moved).to_string(),
            );
        } else {
            let mut message = rust_i18n::t!(
                "organizer.summary_with_issues",
                moved = summary.moved,
                skipped = summary.skipped,
                failed = summary.failed,
            )
            .to_string();
            if !summary.issue_details.is_empty() {
                message.push('\n');
                message.push_str(&summary.issue_details.join("\n"));
            }
            if summary.additional_issues > 0 {
                message.push('\n');
                message.push_str(
                    rust_i18n::t!(
                        "organizer.additional_issues",
                        count = summary.additional_issues,
                    )
                    .as_ref(),
                );
            }
            self.notifications
                .persistent_warning("organizer_issues", message);
        }
    }

    fn invalidate_folder_and_tab_caches(&mut self, folder: &Path) {
        self.invalidate_directory_caches(folder);
        self.invalidate_miller_column_caches(folder);
        // Keep sidebar folder tree in sync with file operations (delete/rename/move)
        self.sidebar_tree.clear_children(folder);
        let folder_norm = Self::normalize_for_match(folder);
        self.clear_tab_cache_for_normalized_path(&folder_norm);
    }

    fn invalidate_folder_listing_and_tab_caches(&mut self, folder: &Path) {
        self.invalidate_directory_listing_caches(folder);
        self.invalidate_miller_column_caches(folder);
        self.sidebar_tree.clear_children(folder);
        let folder_norm = Self::normalize_for_match(folder);
        self.clear_tab_cache_for_normalized_path(&folder_norm);
        self.enqueue_disk_cache_invalidations(vec![folder.to_path_buf()]);
        self.schedule_folder_cover_refresh(folder);
    }

    fn update_renamed_item_in_place(
        items: &mut [crate::domain::file_entry::FileEntry],
        old_path: &Path,
        old_path_norm: &str,
        new_path: &Path,
        new_name: &str,
    ) {
        if let Some(item) = items.iter_mut().find(|item| {
            item.path == old_path || Self::normalize_for_match(&item.path) == old_path_norm
        }) {
            item.path = new_path.to_path_buf();
            item.name = new_name.to_string();
        }
    }

    fn apply_rename_completed_to_memory(
        &mut self,
        path: &Path,
        new_name: &str,
        parent_folder: &Path,
    ) -> PathBuf {
        let old_path = path.to_path_buf();
        let new_path = parent_folder.join(new_name);
        let path_str = Self::normalize_for_match(path);

        if let Some(selected) = &mut self.selected_file {
            if Self::normalize_for_match(&selected.path) == path_str {
                selected.path = new_path.clone();
                selected.name = new_name.to_string();
            }
        }

        if self.multi_selection.remove(&old_path) {
            self.multi_selection.insert(new_path.clone());
        }

        let should_destroy_preview = match self.media_preview.as_ref() {
            Some(crate::ui::components::media_preview::MediaPreview::Video(player)) => {
                Self::normalize_for_match(&player.path) == path_str
            }
            _ => false,
        };
        if should_destroy_preview {
            self.destroy_media_preview();
        }

        // Update items in-place so no full folder reload is needed.
        // Prefer exact PathBuf equality and only fall back to normalized matching
        // for verbatim-prefix or casing differences.
        let items_diverged = !Arc::ptr_eq(&self.items, &self.all_items);
        self.invalidate_and_schedule_items_rebuild();
        let all_items = self.all_items_mut();
        Self::update_renamed_item_in_place(all_items, &old_path, &path_str, &new_path, new_name);
        if items_diverged {
            let items = Arc::make_mut(&mut self.items);
            Self::update_renamed_item_in_place(items, &old_path, &path_str, &new_path, new_name);
        } else {
            self.items = Arc::clone(&self.all_items);
        }
        self.rebuild_group_projection();
        self.reconcile_visible_selection_index();

        // Move thumbnail cache entries from old path to new path so existing
        // thumbnails remain visible without needing re-extraction.
        if let Some(texture) = self.cache_manager.texture_cache.pop(&old_path) {
            self.cache_manager
                .texture_cache
                .put(new_path.clone(), texture);
        }
        if let Some((data, w, h)) = self.cache_manager.pop_rgba_data(&old_path) {
            self.cache_manager
                .put_rgba_data(new_path.clone(), data, w, h);
        }
        if let Some(bucket) = self.cache_manager.attempted_thumbnail_bucket.pop(&old_path) {
            self.cache_manager
                .attempted_thumbnail_bucket
                .put(new_path.clone(), bucket);
        }
        self.cache_manager.loading_set.remove(&old_path);
        self.cache_manager.failed_thumbnails.pop(&old_path);
        // Clear any stale failure record under the new path.
        self.cache_manager.failed_thumbnails.pop(&new_path);

        new_path
    }

    fn remap_visual_caches_for_path(&mut self, old_path: &Path, new_path: &Path) {
        if old_path == new_path {
            return;
        }

        let old_path = old_path.to_path_buf();
        let new_path = new_path.to_path_buf();

        if let Some(texture) = self.cache_manager.texture_cache.pop(&old_path) {
            self.cache_manager
                .texture_cache
                .put(new_path.clone(), texture);
        }
        if let Some((data, w, h)) = self.cache_manager.pop_rgba_data(&old_path) {
            self.cache_manager
                .put_rgba_data(new_path.clone(), data, w, h);
        }
        if let Some(bucket) = self.cache_manager.attempted_thumbnail_bucket.pop(&old_path) {
            self.cache_manager
                .attempted_thumbnail_bucket
                .put(new_path.clone(), bucket);
        }

        if let Some(folder_preview) = self.cache_manager.folder_preview_cache.pop(&old_path) {
            self.cache_manager
                .folder_preview_cache
                .put(new_path.clone(), folder_preview);
        }

        let had_pending_upload = self.cache_manager.pending_upload_set.remove(&old_path);
        let mut remapped_pending_upload = false;
        for thumbnail in self.pending_thumbnails.iter_mut() {
            if thumbnail.path == old_path {
                thumbnail.path = new_path.clone();
                remapped_pending_upload = true;
            }
        }
        if had_pending_upload && remapped_pending_upload {
            self.cache_manager
                .pending_upload_set
                .insert(new_path.clone());
        }

        self.thumbnail_queue
            .remove_paths(std::slice::from_ref(&old_path));
        self.cache_manager.loading_set.remove(&old_path);
        self.cache_manager.failed_thumbnails.pop(&old_path);
        self.cache_manager.failed_thumbnails.pop(&new_path);
        self.cache_manager
            .forget_thumbnail_request_cooldown(&old_path);
        self.cache_manager
            .forget_thumbnail_request_cooldown(&new_path);

        self.cache_manager.folder_preview_loading.remove(&old_path);
        self.cache_manager
            .forget_folder_preview_request_cooldown(&old_path);
        self.cache_manager
            .forget_folder_preview_request_cooldown(&new_path);
        if self.pending_folder_preview_replace.remove(&old_path) {
            self.pending_folder_preview_replace.insert(new_path.clone());
        }
        if self
            .suppress_next_folder_preview_invalidation
            .remove(&old_path)
        {
            self.suppress_next_folder_preview_invalidation
                .insert(new_path);
        }
    }

    fn enqueue_thumbnail_cache_renames(&self, moves: &[(PathBuf, PathBuf)]) {
        if moves.is_empty() {
            return;
        }

        use crate::app::init_workers::CacheInvalidationEntry;
        let entries: Vec<_> = moves
            .iter()
            .map(|(source, dest)| CacheInvalidationEntry {
                path: source.clone(),
                force: false,
                preserve_folder_cover_metadata: true,
                rename_to: Some(dest.clone()),
            })
            .collect();
        if let Err(err) = self
            .file_operation_state
            .disk_cache_invalidation_sender
            .send(entries)
        {
            warn_disk_cache_invalidation_disconnected("thumbnail cache rename", err.0.len());
        }
    }

    fn handle_rename_completed(
        &mut self,
        path: PathBuf,
        new_name: String,
        parent_folder: PathBuf,
        current_path_norm: &str,
    ) {
        let selection_moved_away_from_renamed_item =
            self.selected_file.as_ref().is_some_and(|selected| {
                Self::normalize_for_match(&selected.path) != Self::normalize_for_match(&path)
            });
        let parent_str = Self::normalize_for_match(parent_folder.as_path());
        self.invalidate_folder_and_tab_caches(&parent_folder);
        self.invalidate_panel_tab_snapshots_for_path(&path);
        let new_path =
            self.apply_rename_completed_to_memory(&path, &new_name, parent_folder.as_path());
        self.sidebar_tree.remap_renamed_folder(&path, &new_path);
        self.move_tag_assignments_for_path(&path, &new_path);
        self.remap_auto_tag_rule_folders(&path, &new_path);

        if self.global_search.active {
            if let Some(result) = self.global_search.results.iter_mut().find(|result| {
                result
                    .full_path
                    .eq_ignore_ascii_case(&path.to_string_lossy())
            }) {
                result.full_path = new_path.to_string_lossy().into_owned();
                result.name.clone_from(&new_name);
                self.global_search.results_generation =
                    self.global_search.results_generation.wrapping_add(1);
                self.global_search.reset_sort_metadata_for_current_results();
            }
            self.request_global_search_refresh();
        }

        // Migrate the disk-cache row from old path to new path so thumbnails
        // are preserved after the in-memory caches are evicted on scroll.
        // Use a rename entry instead of the old forced-invalidate.
        use crate::app::init_workers::CacheInvalidationEntry;
        if let Err(err) = self
            .file_operation_state
            .disk_cache_invalidation_sender
            .send(vec![CacheInvalidationEntry {
                path: path.clone(),
                force: false,
                preserve_folder_cover_metadata: true,
                rename_to: Some(new_path.clone()),
            }])
        {
            warn_disk_cache_invalidation_disconnected("rename completed", err.0.len());
        }

        if parent_str == current_path_norm {
            // Clear the dirty flag set by invalidate_folder_and_tab_caches above.
            // The in-place update already reflects the rename in self.items /
            // self.all_items, so the tab-switch staleness check must not force
            // an unnecessary full reload of the already-correct view.
            // Inactive tabs had their cached items cleared by
            // clear_tab_cache_for_normalized_path and will reload via the
            // empty-items path in sync_from_tab instead.
            self.directory_dirty_registry.clear_dirty(&parent_folder);
            // Only move selection for single (non-batch) renames.
            if self.file_operation_state.batch_rename_progress.is_none()
                && !selection_moved_away_from_renamed_item
            {
                self.pending_select_path = Some(new_path);
            }
            self.pending_items_rebuild = true;
        }
    }

    fn handle_rename_batch_progress(
        &mut self,
        completed: usize,
        total: usize,
        current_name: String,
    ) {
        if total == 0 {
            self.file_operation_state.batch_rename_progress = None;
            return;
        }

        self.file_operation_state.batch_rename_progress =
            Some(crate::app::file_operation_state::BatchRenameProgress {
                completed: completed.min(total),
                total,
                current_name: Some(current_name),
            });
    }

    fn handle_rename_batch_completed(
        &mut self,
        count: usize,
        origin: crate::domain::undo::OperationOrigin,
    ) {
        // Each item was already handled incrementally by handle_rename_completed
        // (in-place path/name update, cache key migration, dirty-flag cleanup).
        // This handler only finalises the progress indicator and shows the toast.
        self.file_operation_state.batch_rename_progress = None;
        if count > 0 {
            let key = match origin {
                crate::domain::undo::OperationOrigin::User => "batch_rename.progress_complete",
                crate::domain::undo::OperationOrigin::Undo => "undo.rename_completed",
            };
            self.notifications
                .success(rust_i18n::t!(key, count = count).to_string());
        }
    }

    fn handle_recycle_bin_changed(&mut self) {
        #[cfg(debug_assertions)]
        log::debug!("[RECYCLE] Change detected; scheduling a debounced refresh.");
        self.queue_recycle_bin_refresh();
    }

    pub(super) fn handle_parent_folder_updates(
        &mut self,
        parent_folders: Vec<PathBuf>,
        current_path_norm: &str,
    ) {
        let mut should_reload_current = false;
        for parent in parent_folders {
            self.invalidate_folder_and_tab_caches(&parent);
            let parent_str = Self::normalize_for_match(parent.as_path());
            if parent_str == current_path_norm {
                should_reload_current = true;
            }
        }

        if should_reload_current {
            self.loaded_path.clear();
            self.reload_current_folder_preserving_icon_cache();
        }
    }

    pub(in crate::app::operations) fn restore_app_focus(&self) {
        use crate::infrastructure::windows::window_subclass::{layout_phase, WindowLayoutPhase};

        // The native phase is updated by WM_SIZE before egui necessarily sees
        // the minimized viewport state, closing the completion-event race.
        if self.layout.saved_is_minimized || layout_phase() == WindowLayoutPhase::Minimized {
            return;
        }

        if let Some(hwnd) = self.native_hwnd {
            if crate::infrastructure::windows::is_window_minimized(hwnd) {
                return;
            }
        }
        // Reclaim focus only from this app's own Shell dialogs. A background
        // operation must not pull the user away from another application.
        if !crate::infrastructure::windows::may_reclaim_foreground() {
            return;
        }
        // Let winit focus only a visible window. Calling the native restore helper
        // here creates a race where a minimize between the checks above is undone.
        self.ui_ctx
            .send_viewport_cmd(eframe::egui::ViewportCommand::Focus);
        self.ui_ctx.request_repaint();
    }

    fn handle_drive_rename_completed(&mut self, drive_path: PathBuf, new_label: String) {
        let drive_path_str = drive_path.to_string_lossy().to_string();
        let display_name =
            crate::infrastructure::windows::format_drive_display_name(&drive_path_str, &new_label);
        if let Some((_, label)) = self
            .drive_state
            .disks
            .iter_mut()
            .find(|(path, _)| *path == drive_path_str)
        {
            *label = display_name.clone();
        }
        self.drive_state.remove_cached_drive_info(&drive_path_str);

        if self.navigation_state.is_computer_view {
            self.setup_computer_view();
            let _ = self.select_item_by_path(&drive_path);
            self.sync_to_tab();
        }

        self.notifications.success(rust_i18n::t!(
            "operations.rename_drive_success",
            drive = drive_path_str,
            name = if new_label.is_empty() {
                rust_i18n::t!("drive_types.default_label").to_string()
            } else {
                new_label
            }
        ));
        self.restore_app_focus();
    }

    fn handle_drive_rename_failed(&mut self, drive_path: PathBuf, error: String, cancelled: bool) {
        let drive_path_str = drive_path.to_string_lossy().to_string();
        if cancelled {
            self.notifications.warning(rust_i18n::t!(
                "operations.rename_drive_cancelled",
                drive = drive_path_str
            ));
            self.restore_app_focus();
            return;
        }

        self.notifications.error(rust_i18n::t!(
            "operations.rename_drive_error",
            drive = drive_path_str,
            error = error
        ));
        self.restore_app_focus();
    }

    fn handle_copy_completed(
        &mut self,
        dest_folder: PathBuf,
        copied_dests: Vec<PathBuf>,
        current_path_norm: &str,
    ) {
        let dest_str = Self::normalize_for_match(dest_folder.as_path());
        self.invalidate_folder_listing_and_tab_caches(&dest_folder);
        self.invalidate_panel_tab_snapshots_for_paths(&copied_dests);

        // Retry files that previously failed thumbnail extraction while copy was in progress.
        self.cache_manager.clear_failed();
        crate::workers::thumbnail::clear_all_failures();

        // Clear write-activity markers for the files/folders we just copied so the
        // stability guard does not delay thumbnail generation after Shell completes.
        // These paths were fully written by Windows Shell — they are safe to read.
        if !copied_dests.is_empty() {
            crate::infrastructure::windows::file_flags::clear_write_activity_after_completed_file_operation(
                &copied_dests,
            );
            self.clear_tag_assignments_for_copied_paths(&copied_dests);
        }

        if dest_str == current_path_norm {
            #[cfg(debug_assertions)]
            log::debug!(
                "[COPY] Dest folder matches current view, reloading: {}",
                self.navigation_state.current_path
            );
            self.loaded_path.clear();
            self.reload_current_folder_preserving_icon_cache();
        }

        // Reload inactive dual panel if it shows the destination folder
        self.reload_inactive_panel_if_matches(&[&dest_folder]);

        // Suppress watcher-triggered reloads for 2 seconds to avoid redundant
        // reloads from filesystem events generated by the Shell copy operation.
        self.watcher_cooldown_until = Some(Instant::now() + Duration::from_secs(2));
    }

    fn handle_compression_completed(
        &mut self,
        dest_folder: PathBuf,
        archive_path: PathBuf,
        current_path_norm: &str,
    ) {
        let dest_str = Self::normalize_for_match(dest_folder.as_path());
        self.invalidate_folder_listing_and_tab_caches(&dest_folder);

        // The archive was fully written and renamed into place by the worker —
        // it is safe to read for thumbnails immediately.
        crate::infrastructure::windows::file_flags::clear_write_activity_after_completed_file_operation(
            std::slice::from_ref(&archive_path),
        );

        if dest_str == current_path_norm {
            self.loaded_path.clear();
            self.reload_current_folder_preserving_icon_cache();
        }

        // Reload inactive dual panel if it shows the destination folder
        self.reload_inactive_panel_if_matches(&[&dest_folder]);

        // Suppress watcher-triggered reloads for 2 seconds to avoid redundant
        // reloads from filesystem events generated by the archive write.
        self.watcher_cooldown_until = Some(Instant::now() + Duration::from_secs(2));

        let archive_name = archive_path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        self.notifications.success(rust_i18n::t!(
            "operations.compress_completed",
            name = archive_name
        ));
    }

    fn handle_image_conversion_completed(
        &mut self,
        dest_folder: PathBuf,
        converted_path: PathBuf,
        current_path_norm: &str,
    ) {
        let dest_str = Self::normalize_for_match(dest_folder.as_path());
        self.invalidate_folder_listing_and_tab_caches(&dest_folder);
        crate::infrastructure::windows::file_flags::clear_write_activity_after_completed_file_operation(
            std::slice::from_ref(&converted_path),
        );

        if dest_str == current_path_norm {
            self.loaded_path.clear();
            self.reload_current_folder_preserving_icon_cache();
        }

        self.reload_inactive_panel_if_matches(&[&dest_folder]);
        self.watcher_cooldown_until = Some(Instant::now() + Duration::from_secs(2));

        let name = converted_path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        self.notifications
            .success(rust_i18n::t!("operations.convert_completed", name = name));
    }

    fn handle_move_completed(
        &mut self,
        source_folder: PathBuf,
        dest_folder: PathBuf,
        source_path: PathBuf,
        moved_dest: Option<PathBuf>,
        current_path_norm: &str,
    ) {
        let source_str = Self::normalize_for_match(source_folder.as_path());
        let dest_str = Self::normalize_for_match(dest_folder.as_path());

        self.invalidate_folder_listing_and_tab_caches(&source_folder);
        self.invalidate_folder_listing_and_tab_caches(&dest_folder);
        self.invalidate_panel_tab_snapshots_for_path(&source_path);
        if let Some(dest_path) = moved_dest.as_ref() {
            self.invalidate_panel_tab_snapshots_for_path(dest_path);
        }

        self.cache_manager.clear_failed();
        crate::workers::thumbnail::clear_all_failures();

        // Clear write-activity markers for the moved file so thumbnail generation
        // is not delayed by the stability guard.
        if let Some(dest_path) = moved_dest.as_ref() {
            crate::infrastructure::windows::file_flags::clear_write_activity_after_completed_file_operation(
                std::slice::from_ref(dest_path),
            );
            self.remap_visual_caches_for_path(&source_path, dest_path);
            self.move_tag_assignments_for_path(&source_path, dest_path);
            self.remap_auto_tag_rule_folders(&source_path, dest_path);
            self.enqueue_thumbnail_cache_renames(&[(source_path.clone(), dest_path.clone())]);
            self.reload_visible_tag_views();
        }

        if current_path_norm == source_str {
            #[cfg(debug_assertions)]
            log::debug!(
                "[MOVE] Source folder matches current view, reloading: {}",
                self.navigation_state.current_path
            );
            self.loaded_path.clear();
            self.reload_current_folder_preserving_icon_cache();
        }

        if current_path_norm == dest_str {
            #[cfg(debug_assertions)]
            log::debug!(
                "[MOVE] Dest folder matches current view, reloading: {}",
                self.navigation_state.current_path
            );
            self.loaded_path.clear();
            self.reload_current_folder_preserving_icon_cache();
        }

        // Reload inactive dual panel if it shows source or destination
        self.reload_inactive_panel_if_matches(&[&source_folder, &dest_folder]);
        self.rerun_search_view();

        // Suppress watcher-triggered reloads for 2 seconds to avoid redundant
        // reloads from filesystem events generated by the Shell move operation.
        self.watcher_cooldown_until = Some(Instant::now() + Duration::from_secs(2));
    }

    fn handle_move_batch_completed(
        &mut self,
        source_folders: Vec<PathBuf>,
        dest_folder: PathBuf,
        moved_files: Vec<PathBuf>,
        known_moved_pairs: Vec<(PathBuf, PathBuf)>,
        fast_moved_directory: Option<(PathBuf, PathBuf)>,
        current_path_norm: &str,
    ) {
        let dest_str = Self::normalize_for_match(dest_folder.as_path());

        self.cache_manager.clear_failed();
        crate::workers::thumbnail::clear_all_failures();

        let moved_dests: Vec<std::path::PathBuf> = known_moved_pairs
            .iter()
            .map(|(_, dest)| dest.clone())
            .collect();
        if !moved_dests.is_empty() {
            crate::infrastructure::windows::file_flags::clear_write_activity_after_completed_file_operation(
                &moved_dests,
            );
        }
        for (source, dest) in &known_moved_pairs {
            self.remap_visual_caches_for_path(source, dest);
        }
        self.move_tag_assignments_for_paths(&known_moved_pairs);
        for (source, dest) in &known_moved_pairs {
            self.remap_auto_tag_rule_folders(source, dest);
        }
        self.enqueue_thumbnail_cache_renames(&known_moved_pairs);
        if !known_moved_pairs.is_empty() {
            self.reload_visible_tag_views();
        }
        if let Some((source, destination)) = fast_moved_directory {
            // Descendant paths were intentionally not enumerated. Invalidate
            // both subtree caches and rediscover folder covers at the new root.
            self.invalidate_folder_listing_and_tab_caches(&source);
            self.invalidate_folder_listing_and_tab_caches(&destination);
            self.enqueue_disk_cache_invalidations_forced(vec![source, destination.clone()]);
            self.schedule_folder_cover_refresh(&destination);
        }

        for source_folder in &source_folders {
            self.invalidate_folder_listing_and_tab_caches(source_folder);
        }
        self.invalidate_folder_listing_and_tab_caches(&dest_folder);
        let moved_paths: Vec<PathBuf> = moved_files
            .iter()
            .chain(moved_dests.iter())
            .cloned()
            .collect();
        self.invalidate_panel_tab_snapshots_for_paths(&moved_paths);

        // If any moved file was a folder cover, force re-discovery.
        match self.app_state_db.try_get_folder_covers(&source_folders) {
            crate::infrastructure::app_state_db::FolderCoverReadOutcome::Completed(covers) => {
                for source_folder in &source_folders {
                    if covers
                        .get(source_folder)
                        .is_some_and(|cover| moved_files.iter().any(|file| file == cover))
                    {
                        self.remove_folder_cover_without_blocking(source_folder, true);
                        self.cache_manager.invalidate_folder_preview(source_folder);
                        #[cfg(debug_assertions)]
                        log::debug!(
                            "[MOVE-BATCH] Moved file was folder cover for {:?}, requesting recalculation",
                            source_folder
                        );
                    }
                }
            }
            crate::infrastructure::app_state_db::FolderCoverReadOutcome::Busy
            | crate::infrastructure::app_state_db::FolderCoverReadOutcome::Failed => {
                for source_folder in &source_folders {
                    self.schedule_folder_cover_refresh(source_folder);
                }
            }
        }

        let mut should_reload_source_view = false;
        for source_folder in &source_folders {
            let source_str = Self::normalize_for_match(source_folder.as_path());
            if current_path_norm == source_str {
                should_reload_source_view = true;
            }
        }

        if should_reload_source_view {
            self.loaded_path.clear();
            self.reload_current_folder_preserving_icon_cache();
        }

        if current_path_norm == dest_str {
            #[cfg(debug_assertions)]
            log::debug!(
                "[MOVE-BATCH] Dest folder matches current view, reloading: {}",
                self.navigation_state.current_path
            );
            self.loaded_path.clear();
            self.reload_current_folder_preserving_icon_cache();
        }

        // Reload inactive dual panel if it shows any affected folder
        let mut affected: Vec<&PathBuf> = source_folders.iter().collect();
        affected.push(&dest_folder);
        self.reload_inactive_panel_if_matches(&affected);
        self.rerun_search_view();

        // Suppress watcher-triggered reloads for 2 seconds to avoid redundant
        // reloads from filesystem events generated by the Shell move operation.
        self.watcher_cooldown_until = Some(Instant::now() + Duration::from_secs(2));
    }

    fn handle_file_operation_finished(&mut self, refresh_current_view: bool) {
        self.file_operation_state.file_ops_in_progress = self
            .file_operation_state
            .file_ops_in_progress
            .saturating_sub(1);
        log::info!(
            "[FILE-OP] handle_file_operation_finished: ops_remaining={}",
            self.file_operation_state.file_ops_in_progress
        );
        if self.file_operation_state.file_ops_in_progress == 0 {
            if self
                .file_operation_state
                .batch_rename_progress
                .as_ref()
                .is_some_and(|progress| progress.completed >= progress.total)
            {
                self.file_operation_state.batch_rename_progress = None;
            }
            self.pending_auto_reload = false;
            // Keep pending_deletions until folder load completion to avoid stale thumbnail retries.
            self.maybe_clear_pending_deletions();

            // Shell dialogs (copy/move/delete/rename) steal focus from the app
            // window (especially via the proxy HWND). Restore it when the last
            // operation in the batch finishes.
            self.restore_app_focus();

            if !refresh_current_view {
                self.watcher_cooldown_until = Some(Instant::now() + Duration::from_secs(2));
                return;
            }

            // Watcher events were drained but not processed while ops were active.
            // Force a full reload so the view reflects the final state of the folder.
            if !crate::domain::special_paths::is_virtual_path(&self.navigation_state.current_path) {
                if self.is_loading_folder {
                    self.watcher_cooldown_until = Some(Instant::now() + Duration::from_secs(2));
                    return;
                }

                let current = PathBuf::from(&self.navigation_state.current_path);
                log::info!("[FILE-OP] Invalidating cache for current={:?}", current);
                self.directory_dirty_registry.mark_dirty(&current);
                self.directory_cache.invalidate(&current);
                self.invalidate_panel_tab_snapshots_for_path(&current);
                if let Some(ref di) = self.directory_index {
                    let _ = di.invalidate(&current);
                }

                // Also invalidate the PARENT folder's caches (DirectoryCache +
                // DirectoryIndex).  When a file operation happens inside folder B,
                // Windows updates B's LastWriteTime.  But BOTH cache layers for the
                // parent folder A still hold B's old `modified` timestamp.  The
                // DirectoryIndex (SQLite) mtime validation compares A's own mtime
                // (which did NOT change) against the index timestamp, so it passes
                // and serves stale data.  Invalidating both layers forces a full
                // disk re-read when navigating back to A.
                if let Some(parent) = current.parent() {
                    log::info!("[FILE-OP] Invalidating cache for parent={:?}", parent);
                    let parent_buf = parent.to_path_buf();
                    self.directory_dirty_registry.mark_dirty(&parent_buf);
                    self.directory_cache.invalidate(&parent_buf);
                    self.invalidate_panel_tab_snapshots_for_path(&parent_buf);
                    if let Some(ref di) = self.directory_index {
                        let _ = di.invalidate(&parent_buf);
                    }
                }

                self.loaded_path.clear();
                self.reload_current_folder_preserving_icon_cache();

                // Also reload the inactive dual panel if it exists
                // (its folder may have been affected by the operation)
                if self.dual_panel_enabled {
                    if let Some(ref snapshot) = self.dual_panel_inactive_state {
                        let inactive_path = PathBuf::from(&snapshot.path);
                        self.directory_dirty_registry.mark_dirty(&inactive_path);
                        self.directory_cache.invalidate(&inactive_path);
                        self.invalidate_panel_tab_snapshots_for_path(&inactive_path);
                        if let Some(ref di) = self.directory_index {
                            let _ = di.invalidate(&inactive_path);
                        }
                    }
                    self.with_inactive_panel(|app| {
                        app.reload_folder_for_inactive();
                    });
                }

                // Suppress watcher-triggered reloads for 2 seconds after the
                // forced reload. Archive extraction creates many files, causing the
                // watcher to fire events for seconds afterward. Without this
                // cooldown the status bar item count keeps flickering.
                self.watcher_cooldown_until = Some(Instant::now() + Duration::from_secs(2));
            }
        }
    }
}

#[cfg(test)]
mod disk_cache_invalidation_tests {
    use crate::app::init_workers::CacheInvalidationEntry;
    use std::path::PathBuf;
    use std::sync::mpsc;

    /// A dropped receiver must make the send fail observably (not silently), and
    /// the failed payload must be recoverable so the count can be logged — this
    /// is the exact contract the rename/move handlers rely on via `err.0.len()`.
    #[test]
    fn disconnected_channel_send_returns_recoverable_error() {
        let (tx, rx) = mpsc::channel::<Vec<CacheInvalidationEntry>>();
        drop(rx);

        let entries = vec![
            CacheInvalidationEntry {
                path: PathBuf::from(r"C:\a\one.png"),
                force: false,
                preserve_folder_cover_metadata: true,
                rename_to: Some(PathBuf::from(r"C:\a\one_new.png")),
            },
            CacheInvalidationEntry {
                path: PathBuf::from(r"C:\a\two.png"),
                force: false,
                preserve_folder_cover_metadata: false,
                rename_to: None,
            },
        ];

        let err = tx
            .send(entries)
            .expect_err("send must fail on dropped receiver");
        assert_eq!(err.0.len(), 2);
    }
}
