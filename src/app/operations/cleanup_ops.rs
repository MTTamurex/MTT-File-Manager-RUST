//! Cleanup feature operations
//!
//! Orchestrates a cleanup run on `ImageViewerApp`: read-only scan on a
//! worker thread, review/selection state, confirmation guards, dispatch of
//! the per-item delete through the shell operation worker, and completion
//! bookkeeping (summary, history, view refresh).

use crate::app::state::ImageViewerApp;
use crate::application::{AppNotification, NotificationAction};
use crate::domain::cleanup::{CleanupDeleteMode, CleanupPhase, CleanupRunSummary};
use crate::infrastructure::cleanup_rules::categories_for_drive;
use crate::infrastructure::cleanup_scan::{run_cleanup_scan, CleanupScanJob, CleanupScanMessage};
use crate::workers::file_operation_worker::{CleanupDeleteItem, FileOperationRequest};
use rust_i18n::t;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc};
use std::time::UNIX_EPOCH;

impl ImageViewerApp {
    /// Entry point from the drive context menu: opens the modal and scans
    /// the cleanup roots that live on `drive_root`.
    pub fn open_cleanup_modal(&mut self, drive_root: PathBuf) {
        if self.cleanup_state.is_active() {
            return;
        }
        if self.cleanup_state.delete_running {
            // One run at a time: its progress is in the operations panel.
            self.file_operation_state.copy_panel.restore();
            self.notifications
                .info(t!("cleanup.already_running").to_string());
            return;
        }
        self.cleanup_state.drive_root = Some(drive_root);
        self.start_cleanup_scan();
    }

    /// True when the drive hosts at least one cleanup root (gates the drive
    /// context-menu entry).
    pub fn drive_has_cleanup_roots(drive_root: &std::path::Path) -> bool {
        !categories_for_drive(drive_root).is_empty()
    }

    /// Closes the modal, cancelling any in-flight scan or delete.
    pub fn close_cleanup_modal(&mut self) {
        self.cancel_cleanup();
        self.cleanup_state.reset();
    }

    /// Starts a fresh read-only scan of the built-in categories on the
    /// selected drive. Also used to re-scan from the review step.
    fn start_cleanup_scan(&mut self) {
        if self.cleanup_state.phase == CleanupPhase::Scanning {
            return;
        }
        let categories = self
            .cleanup_state
            .drive_root
            .as_deref()
            .map(categories_for_drive)
            .unwrap_or_default();
        if categories.is_empty() {
            self.cleanup_state.phase =
                CleanupPhase::Failed(t!("cleanup.error_no_roots").to_string());
            return;
        }

        let cutoff_unix = now_unix().saturating_sub(self.cleanup_state.age_hours * 3600);
        let generation = self.cleanup_state.next_scan_generation();
        self.cleanup_state.begin_scan(cutoff_unix);
        self.cleanup_state.review_categories =
            categories.iter().map(|category| category.id).collect();
        let (sender, receiver) = mpsc::channel();
        self.cleanup_state.scan_receiver = Some(receiver);

        let cancel = Arc::clone(&self.cleanup_state.scan_cancel);
        let progress = Arc::clone(&self.cleanup_state.scan_progress);
        let spawn_result = crate::spawn_named("cleanup-scan", move || {
            run_cleanup_scan(CleanupScanJob {
                categories,
                cutoff_unix,
                cancel,
                progress,
                sender,
                generation,
            });
        });

        if spawn_result.is_err() {
            log::error!("[Cleanup] Failed to spawn scan thread");
            self.cleanup_state.scan_receiver = None;
            self.cleanup_state.phase =
                CleanupPhase::Failed(t!("cleanup.error_scan_failed").to_string());
        } else {
            self.ui_ctx.request_repaint();
        }
    }

    /// Re-scans when the age filter changes from the review UI.
    pub fn set_cleanup_age_hours(&mut self, hours: u64) {
        if self.cleanup_state.age_hours == hours {
            return;
        }
        self.cleanup_state.age_hours = hours;
        self.save_preferences();
        self.start_cleanup_scan();
    }

    pub fn set_cleanup_delete_mode(&mut self, mode: CleanupDeleteMode) {
        if self.cleanup_state.delete_mode == mode {
            return;
        }
        self.cleanup_state.delete_mode = mode;
        self.save_preferences();
    }

    /// Cancels an in-flight scan. A confirmed run is cancelled from its
    /// operations panel job instead.
    pub fn cancel_cleanup(&mut self) {
        if self.cleanup_state.phase == CleanupPhase::Scanning {
            self.cleanup_state
                .scan_cancel
                .store(true, Ordering::Relaxed);
        }
    }

    /// Opens the details view of the last finished run (from its
    /// notification). Ignored while another scan or review is open.
    pub fn show_cleanup_details(&mut self) {
        if self.cleanup_state.phase != CleanupPhase::Idle {
            return;
        }
        if let Some(summary) = self.cleanup_state.last_summary.clone() {
            self.cleanup_state.summary = Some(summary);
            self.cleanup_state.phase = CleanupPhase::Completed;
        }
    }

    /// Confirms the reviewed selection, closes the modal and starts the run as
    /// a deletion job of the operations panel (minimizable, cancellable).
    pub fn confirm_cleanup(&mut self) {
        if self.cleanup_state.phase != CleanupPhase::Review {
            return;
        }
        let selected = self.cleanup_state.selection.selected_items();
        if selected.is_empty() {
            return;
        }

        // Guard: never delete anything that is (an ancestor of) a folder
        // currently open in a panel or any tab.
        if selected
            .iter()
            .any(|(path, _)| self.path_is_same_or_ancestor_of_any_open_folder(path))
        {
            self.notifications
                .warning(t!("cleanup.guard_open_panel").to_string());
            return;
        }

        let permanent = self.cleanup_state.delete_mode == CleanupDeleteMode::Permanent;
        // The cutoff captured at scan time is reused so the worker's stale
        // rejection matches what the user reviewed.
        let cutoff_unix = self.cleanup_state.scan_cutoff_unix;
        let items = selected
            .into_iter()
            .map(|(path, size)| CleanupDeleteItem { path, size })
            .collect();

        self.file_operation_state.file_ops_in_progress += 1;
        let request = FileOperationRequest::cleanup_delete(
            items,
            permanent,
            cutoff_unix,
            self.cleanup_state.title(),
            self.shell_op_hwnd(),
        );
        if self
            .file_operation_state
            .file_op_sender
            .send(request)
            .is_err()
        {
            self.file_operation_state.file_ops_in_progress = self
                .file_operation_state
                .file_ops_in_progress
                .saturating_sub(1);
            log::warn!("[Cleanup] Worker channel closed on cleanup delete");
            self.cleanup_state.phase =
                CleanupPhase::Failed(t!("cleanup.error_scan_failed").to_string());
            return;
        }
        self.cleanup_state.delete_running = true;
        self.cleanup_state.last_summary = None;
        self.cleanup_state.reset();
    }

    /// Drains scan-worker messages (called once per frame).
    pub fn poll_cleanup_updates(&mut self) {
        let receiver = match self.cleanup_state.scan_receiver.take() {
            Some(receiver) => receiver,
            None => return,
        };
        loop {
            match receiver.try_recv() {
                Ok(CleanupScanMessage::Completed {
                    generation,
                    candidates,
                    truncated,
                }) => {
                    if generation == self.cleanup_state.current_scan_generation()
                        && self.cleanup_state.phase == CleanupPhase::Scanning
                    {
                        self.cleanup_state.accept_scan_result(candidates, truncated);
                        self.ui_ctx.request_repaint();
                        return;
                    }
                    // Stale result from a superseded scan: keep draining.
                }
                Ok(CleanupScanMessage::Failed { generation, error }) => {
                    if generation == self.cleanup_state.current_scan_generation()
                        && self.cleanup_state.phase == CleanupPhase::Scanning
                    {
                        self.cleanup_state.phase = CleanupPhase::Failed(error);
                        return;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.cleanup_state.scan_receiver = Some(receiver);
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    // Scan thread died without a message (panic): fail the
                    // phase instead of spinning in Scanning forever.
                    if self.cleanup_state.phase == CleanupPhase::Scanning {
                        self.cleanup_state.phase =
                            CleanupPhase::Failed(t!("cleanup.error_scan_failed").to_string());
                    }
                    return;
                }
            }
        }
    }

    /// Final result of the run (via the file-op result channel): records the
    /// summary and announces it with a notification whose "View details"
    /// opens the summary view. View refresh is done by the caller through the
    /// regular delete-completion path.
    pub(crate) fn handle_cleanup_delete_completed(&mut self, result: CleanupRunResult) {
        // The worker reports completion itself (NoFinished), so the
        // file_ops_in_progress accounting is owned here.
        self.file_operation_state.file_ops_in_progress = self
            .file_operation_state
            .file_ops_in_progress
            .saturating_sub(1);
        self.cleanup_state.delete_running = false;

        let summary = CleanupRunSummary {
            deleted_count: result.deleted_count,
            deleted_bytes: result.freed_bytes,
            skipped: result
                .failed
                .into_iter()
                .map(|(path, reason)| (path.to_string_lossy().into_owned(), reason))
                .collect(),
            aborted: result.aborted,
            permanent: result.permanent,
            finished_at_unix: now_unix(),
        };
        CleanupRunSummary::push_history(&mut self.cleanup_state.history, &summary);
        self.save_preferences();

        let size = crate::infrastructure::windows::formatting::format_size(summary.deleted_bytes);
        let skipped = summary.skipped.len();
        let message = match (summary.aborted, summary.permanent) {
            (true, _) => t!("cleanup.notify_cancelled", size = size, skipped = skipped),
            (false, true) => t!("cleanup.notify_done", size = size, skipped = skipped),
            (false, false) => t!(
                "cleanup.notify_done_recycled",
                size = size,
                skipped = skipped
            ),
        }
        .to_string();
        let notification = if summary.aborted || skipped > 0 {
            AppNotification::warning(message)
        } else {
            AppNotification::success(message)
        };
        self.notifications
            .push(notification.with_action(NotificationAction::ShowCleanupDetails));
        log::info!(
            "[Cleanup] Run finished: deleted={} freed={size} skipped={skipped} aborted={} permanent={}",
            summary.deleted_count,
            summary.aborted,
            summary.permanent,
        );
        self.cleanup_state.last_summary = Some(summary);
    }
}

/// What a finished cleanup run reports to the UI.
pub(crate) struct CleanupRunResult {
    pub deleted_count: usize,
    pub failed: Vec<(PathBuf, String)>,
    pub freed_bytes: u64,
    pub permanent: bool,
    pub aborted: bool,
}

/// Folders whose listings a cleanup run changed: parents of removed items,
/// plus partly removed folders and their parents. Order-preserving, deduped.
pub(crate) fn cleanup_affected_folders(
    deleted_paths: &[PathBuf],
    partial_remaining: &[(PathBuf, u64)],
) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = Vec::new();
    let partial_folders = partial_remaining.iter().map(|(path, _)| path);
    let parents = deleted_paths
        .iter()
        .chain(partial_remaining.iter().map(|(path, _)| path))
        .filter_map(|path| path.parent().map(PathBuf::from));
    for folder in parents.chain(partial_folders.cloned()) {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn affected_folders_cover_parents_and_partial_folders_once() {
        let deleted = vec![
            PathBuf::from("C:\\Temp\\a.tmp"),
            PathBuf::from("C:\\Temp\\b.tmp"),
        ];
        let partial = vec![(PathBuf::from("C:\\Temp\\folder"), 10)];
        assert_eq!(
            cleanup_affected_folders(&deleted, &partial),
            vec![PathBuf::from("C:\\Temp"), PathBuf::from("C:\\Temp\\folder")]
        );
    }
}
