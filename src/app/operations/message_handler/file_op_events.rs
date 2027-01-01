use super::dual_panel_events::panel_matches_affected_folder;
use crate::app::operations::folder_loading::tab_listing_path;
use crate::app::state::ImageViewerApp;
use crate::infrastructure::windows::file_flags::WriteCompletion;
use crate::workers::file_operation_worker::FileOperationResult;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

mod merge;
mod rename;

#[cfg(test)]
mod completion_folder_tests;

fn completion_matches_panel(current_path_norm: &str, folder: &Path) -> bool {
    // Navigation already resolved the drive root. A literal parent from the
    // worker can still be drive-relative, e.g. `D:` for `D:file.jpg`.
    Path::new(current_path_norm).has_root() == folder.has_root()
        && panel_matches_affected_folder(current_path_norm, &[folder])
}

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
        listing: &mut super::BatchListingPath,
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
                    let current_path_norm = listing.normalized(&self.navigation_state.current_path);
                    let (res, merged) = merge::unpack(res);
                    self.refresh_network_locations_after_operation(&res);
                    let end_rename = rename::ends_batch(
                        &res,
                        self.file_operation_state.file_ops_in_progress,
                        self.file_operation_state.batch_rename_progress.as_ref(),
                    );
                    match res {
                        FileOperationResult::MergedTransfer { .. } => unreachable!("nested merge"),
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
                            rename::Origin::Worker,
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
                        FileOperationResult::UndoRecorded(entry) => {
                            // Undo can send its first RenameCompleted before any
                            // batch progress. Only a user rename records an undo.
                            if let crate::domain::undo::UndoEntry::Rename(items) = &entry {
                                if let [item] = items.as_slice() {
                                    self.confirm_worker_rename(&item.from, &item.to);
                                }
                            }
                            self.record_undo(entry);
                        }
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
                        FileOperationResult::ShelfTransferSettled { token, settlement } => {
                            self.shelf.settle(token, settlement);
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
                            completed_at,
                        } => {
                            self.handle_copy_completed(
                                dest_folder,
                                copied_dests,
                                completed_at,
                                current_path_norm,
                            );
                            self.refresh_transfer_listings(merged, false);
                            self.request_global_search_refresh();
                        }
                        FileOperationResult::ClipboardFileCreated { path } => {
                            self.handle_clipboard_file_created(&path);
                        }
                        FileOperationResult::ExtractionFinished {
                            dest_folder,
                            result,
                        } => {
                            // The destination itself may have been created by the worker.
                            let folders = dest_folder
                                .ancestors()
                                .take(2)
                                .map(Path::to_owned)
                                .collect();
                            self.handle_parent_folder_updates(folders, current_path_norm);
                            self.request_global_search_refresh();
                            self.finish_extract_all(&dest_folder, result);
                        }
                        FileOperationResult::CompressionCompleted {
                            dest_folder,
                            archive_path,
                            completed_at,
                        } => {
                            self.handle_compression_completed(
                                dest_folder,
                                archive_path,
                                completed_at,
                                current_path_norm,
                            );
                            self.request_global_search_refresh();
                        }
                        FileOperationResult::ImageConversionCompleted {
                            dest_folder,
                            converted_path,
                            completed_at,
                        } => {
                            self.handle_image_conversion_completed(
                                dest_folder,
                                converted_path,
                                completed_at,
                                current_path_norm,
                            );
                            self.request_global_search_refresh();
                        }
                        FileOperationResult::MoveCompleted {
                            source_folder,
                            dest_folder,
                            source_path,
                            moved_dest,
                            completed_at,
                        } => {
                            self.handle_move_completed(
                                source_folder,
                                dest_folder,
                                source_path,
                                moved_dest,
                                completed_at,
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
                            completed_at,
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
                                merge::MoveTargets {
                                    known_moved_pairs,
                                    merged,
                                    completed_at,
                                },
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
                            completed_at,
                        } => {
                            if !self.organizer_state.operation_finished(operation_id) {
                                continue;
                            }
                            self.handle_move_completed(
                                source_folder,
                                dest_folder,
                                source_path,
                                Some(moved_dest),
                                completed_at,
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
                    if end_rename {
                        self.flush_rename_reloads();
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
                                rename::Origin::Organizer,
                                old_path,
                                new_name,
                                parent,
                                current_path_norm,
                            );
                            self.select_organizer_rename(&new_path);
                            if self.file_operation_state.file_ops_in_progress == 0 {
                                self.flush_rename_reloads();
                            }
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
        origin: rename::Origin,
        path: PathBuf,
        new_name: String,
        parent_folder: PathBuf,
        current_path_norm: &str,
    ) {
        self.invalidate_folder_and_tab_caches(&parent_folder);
        let new_path = parent_folder.join(&new_name);
        let rename = rename::Rename::new(&path, &new_name);
        let active = rename::matches_folder(current_path_norm, &parent_folder);
        let inactive_view = self
            .dual_panel_inactive_state
            .as_ref()
            .filter(|_| self.dual_panel_enabled)
            .map(|panel| panel.path.as_str());
        let inactive = inactive_view.is_some_and(|view| {
            rename::matches_folder(&Self::normalized_listing_path(view), &parent_folder)
        });
        if active || inactive {
            // A focus switch reloads a dirty folder immediately. Live panels
            // handle this change below; deferred scans re-mark their own paths
            // together at the end of the batch.
            self.directory_dirty_registry.clear_dirty(&parent_folder);
        }
        let (from_active, from_inactive) = match origin {
            rename::Origin::Worker => self.check_worker_rename_origin(&rename, active, inactive),
            rename::Origin::Organizer => (false, false),
        };
        let search = std::cell::OnceCell::new();
        let active_rows = rename.for_panel(&self.navigation_state.current_path, active, &search);
        let inactive_rows =
            inactive_view.and_then(|view| rename.for_panel(view, inactive, &search));
        // Other focused views can also contain a result from another folder.
        let focused = active_rows.unwrap_or(&rename);
        let applied = self.apply_rename_to_panel(focused, &new_path, active, from_active);
        if let Some(other) = inactive_rows {
            self.with_inactive_panel(|app| {
                app.apply_rename_to_panel(other, &new_path, inactive, from_inactive)
            });
        }

        if applied
            && matches!(
                self.media_preview.as_ref(),
                Some(crate::ui::components::media_preview::MediaPreview::Video(player))
                    if focused.matches(&player.path)
            )
        {
            self.destroy_media_preview();
        }
        let renamed = [(path.clone(), new_path.clone())];
        self.remap_visual_caches_for_paths(&renamed);
        self.invalidate_listing_subtrees(&[path.clone(), new_path.clone()]);
        self.sidebar_tree.remap_renamed_folder(&path, &new_path);
        // Deferred listings also own their rows: a case-folded tag pass
        // would otherwise remap the sibling before its scan returns.
        self.move_tag_assignments_with_renamed_panels(
            &renamed,
            active_rows.is_some(),
            inactive_rows.is_some(),
        );

        if self.global_search.active {
            let search = search.get_or_init(|| rename.for_search());
            if let Some(result) = self
                .global_search
                .results
                .iter_mut()
                .find(|result| search.matches(Path::new(&result.full_path)))
            {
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

    fn prepare_transfer_reloads(
        &self,
        active: bool,
        matches_inactive: impl FnOnce(&str) -> bool,
    ) -> (bool, bool) {
        super::dual_panel_events::prepare_transfer_reloads(
            matches_inactive,
            active.then_some(self.navigation_state.current_path.as_str()),
            self.dual_panel_inactive_path()
                .filter(|_| self.dual_panel_enabled),
            &self.directory_dirty_registry,
            |path| self.invalidate_listing_storage(path, false),
        )
    }

    fn reload_transfer_panels(&mut self, parents: &[impl AsRef<Path>], active: bool) {
        let panels = self
            .prepare_transfer_reloads(active, |view| panel_matches_affected_folder(view, parents));
        self.reload_prepared_panels(panels);
    }

    pub(super) fn output_parent_matches_view(view: &str, parent: &Path) -> bool {
        completion_matches_panel(&Self::normalized_listing_path(view), parent)
    }

    fn reload_output_parent(&mut self, current_path_norm: &str, parent: &Path) {
        let active = completion_matches_panel(current_path_norm, parent);
        let panels = self.prepare_transfer_reloads(active, |view| {
            Self::output_parent_matches_view(view, parent)
        });
        self.reload_prepared_panels(panels);
    }

    fn reload_prepared_panels(&mut self, (active, inactive): (bool, bool)) {
        if active {
            self.loaded_path.clear();
            self.reload_current_folder_preserving_icon_cache();
        }
        if inactive {
            self.with_inactive_panel(Self::reload_folder_for_inactive);
        }
    }

    pub(super) fn handle_parent_folder_updates(
        &mut self,
        parent_folders: Vec<PathBuf>,
        current_path_norm: &str,
    ) {
        for parent in &parent_folders {
            self.invalidate_folder_and_tab_caches(parent);
        }

        let active = panel_matches_affected_folder(current_path_norm, &parent_folders);
        self.reload_transfer_panels(&parent_folders, active);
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
        completed_at: WriteCompletion,
        current_path_norm: &str,
    ) {
        use crate::infrastructure::diagnostic_logger::navigation_trace::Stage;

        let mut timing = Stage::new("copy_folder_caches");
        self.invalidate_folder_listing_and_tab_caches(&dest_folder);
        let affected = [&dest_folder];
        let active = panel_matches_affected_folder(current_path_norm, &affected);
        let (active, inactive) = self.prepare_transfer_reloads(active, |view| {
            panel_matches_affected_folder(view, &affected)
        });
        timing.lap("copy_tab_snapshots");
        self.invalidate_panel_tab_snapshots_for_paths(&copied_dests);

        // Retry files that previously failed thumbnail extraction while copy was in progress.
        timing.lap("copy_thumbnail_failures");
        self.cache_manager.clear_failed();
        crate::workers::thumbnail::clear_all_failures();

        // Keep the reported destinations intact, including partial results.
        if !copied_dests.is_empty() {
            timing.lap("copy_write_activity");
            completed_at.clear_write_activity(&copied_dests);
            timing.lap("copy_tag_cleanup");
            self.clear_tag_assignments_for_copied_paths(&copied_dests);
        }

        if active {
            timing.lap("copy_active_reload");
            #[cfg(debug_assertions)]
            log::debug!("[COPY] Dest folder matches current view, reloading");
            self.loaded_path.clear();
            self.reload_current_folder_preserving_icon_cache();
        }

        timing.lap("copy_inactive_reload");
        if inactive {
            self.with_inactive_panel(Self::reload_folder_for_inactive);
        }

        // Suppress watcher-triggered reloads for 2 seconds to avoid redundant
        // reloads from filesystem events generated by the Shell copy operation.
        self.watcher_cooldown_until = Some(Instant::now() + Duration::from_secs(2));
    }

    fn handle_compression_completed(
        &mut self,
        dest_folder: PathBuf,
        archive_path: PathBuf,
        completed_at: WriteCompletion,
        current_path_norm: &str,
    ) {
        self.invalidate_folder_listing_and_tab_caches(&dest_folder);

        completed_at.clear_write_activity(std::slice::from_ref(&archive_path));

        self.reload_output_parent(current_path_norm, &dest_folder);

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
        completed_at: WriteCompletion,
        current_path_norm: &str,
    ) {
        self.invalidate_folder_listing_and_tab_caches(&dest_folder);
        completed_at.clear_write_activity(std::slice::from_ref(&converted_path));

        self.reload_output_parent(current_path_norm, &dest_folder);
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
        completed_at: WriteCompletion,
        current_path_norm: &str,
    ) {
        self.invalidate_folder_listing_and_tab_caches(&source_folder);
        self.invalidate_folder_listing_and_tab_caches(&dest_folder);
        self.invalidate_panel_tab_snapshots_for_path(&source_path);
        if let Some(dest_path) = moved_dest.as_ref() {
            self.invalidate_panel_tab_snapshots_for_path(dest_path);
        }

        self.cache_manager.clear_failed();
        crate::workers::thumbnail::clear_all_failures();

        // Preserve writes observed after the move while its result was queued.
        if let Some(dest_path) = moved_dest.as_ref() {
            completed_at.clear_write_activity(std::slice::from_ref(dest_path));
            let moves = [(source_path.clone(), dest_path.clone())];
            self.remap_visual_caches_for_paths(&moves);
            self.move_tag_assignments_for_path(&source_path, dest_path);
            self.enqueue_thumbnail_cache_renames(&moves);
            self.reload_visible_tag_views();
        }

        let affected = [&source_folder, &dest_folder];
        let active = panel_matches_affected_folder(current_path_norm, &affected);
        #[cfg(debug_assertions)]
        if active {
            log::debug!("[MOVE] Current folder affected, reloading");
        }
        self.reload_transfer_panels(&affected, active);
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
        mut targets: merge::MoveTargets,
        fast_moved_directory: Option<(PathBuf, PathBuf)>,
        current_path_norm: &str,
    ) {
        self.cache_manager.clear_failed();
        crate::workers::thumbnail::clear_all_failures();

        let had_moves = !targets.known_moved_pairs.is_empty();
        self.move_tag_assignments_for_paths(&targets.known_moved_pairs);
        targets.separate_merged_directories();
        let known_moved_pairs = targets.known_moved_pairs;
        let moved_dests: Vec<_> = known_moved_pairs
            .iter()
            .map(|(_, dest)| dest.clone())
            .collect();
        if !moved_dests.is_empty() {
            targets.completed_at.clear_write_activity(&moved_dests);
        }
        self.remap_visual_caches_for_paths(&known_moved_pairs);
        self.enqueue_thumbnail_cache_renames(&known_moved_pairs);
        if had_moves {
            self.reload_visible_tag_views();
        }
        if let Some((source, destination)) = fast_moved_directory {
            // Descendant paths were intentionally not enumerated. Invalidate
            // both subtree caches and rediscover folder covers at the new root.
            self.enqueue_disk_cache_invalidations_forced(vec![source.clone(), destination.clone()]);
            self.schedule_folder_cover_refresh(&destination);
            self.refresh_transfer_listings(vec![source, destination], true);
        }

        if !targets.merged.is_empty() {
            self.refresh_merged_move(targets.merged, source_folders, moved_files, moved_dests);
            return;
        }
        for source_folder in &source_folders {
            self.invalidate_folder_listing_and_tab_caches(source_folder);
        }
        self.invalidate_folder_listing_and_tab_caches(&dest_folder);
        // If any moved file was a folder cover, force re-discovery.
        match self.app_state_db.try_get_folder_covers(&source_folders) {
            crate::infrastructure::app_state_db::FolderCoverReadOutcome::Completed(covers) => {
                let moved: std::collections::HashSet<_> = moved_files.iter().collect();
                for source_folder in &source_folders {
                    if covers
                        .get(source_folder)
                        .is_some_and(|cover| moved.contains(cover))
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

        let mut moved_paths = moved_files;
        moved_paths.extend(moved_dests);
        self.invalidate_panel_tab_snapshots_for_paths(&moved_paths);

        let mut affected: Vec<&PathBuf> = source_folders.iter().collect();
        affected.push(&dest_folder);
        let active = panel_matches_affected_folder(current_path_norm, &affected);
        #[cfg(debug_assertions)]
        if active {
            log::debug!("[MOVE-BATCH] Current folder affected, reloading");
        }
        self.reload_transfer_panels(&affected, active);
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

                let current = tab_listing_path(&self.navigation_state.current_path).into_owned();
                log::info!("[FILE-OP] Invalidating cache for current={:?}", current);
                self.invalidate_listing_and_snapshots(&current);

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
                    self.invalidate_listing_and_snapshots(parent);
                }

                // The generic refresh also covers an unrelated inactive folder.
                // Finish invalidating before either pane starts its scan.
                let (reload_inactive, inactive_path) = self
                    .dual_panel_inactive_state
                    .as_ref()
                    .filter(|_| self.dual_panel_enabled)
                    .map(super::dual_panel_events::inactive_operation_refresh)
                    .unwrap_or_default();
                if let Some(inactive_path) = inactive_path {
                    if inactive_path != current && Some(inactive_path.as_path()) != current.parent()
                    {
                        self.invalidate_listing_and_snapshots(&inactive_path);
                    }
                }

                self.reload_prepared_panels((true, reload_inactive));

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
