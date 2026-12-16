//! Cleanup deletion handler
//!
//! Runs a confirmed cleanup as a regular deletion job of the operations panel
//! (progress, current item, minimize to the indicator, Cancel), like other
//! file deletions. Each item is still deleted on its own with revalidation.
//! Safety layers, in order:
//! 1. Every path re-passes `sanitize_operation_path` (drive whitelist, UNC,
//!    device namespace rejection); a rejected path skips only that item.
//! 2. Every item is re-statted: missing = already gone, reparse point =
//!    skipped, modified since the scan cutoff = skipped (stale rejection —
//!    the user confirmed a snapshot, not the live filesystem). Folders are
//!    re-walked: any descendant newer than the cutoff, or one that cannot be
//!    read, skips the whole folder.
//! 3. Deletion is per item with no native UI, so one locked file becomes a
//!    skip, never a dialog storm or an aborted batch. Recycling refuses items
//!    the shell could only delete permanently.

use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::{FileOperationResult, SendHwnd};
use crate::domain::cleanup::CleanupRunSummary;
use crate::infrastructure::copy_engine::{
    CopyJob, CopyRuntime, OperationText, Outcome, OutcomeKind,
};
use crate::infrastructure::delete_engine::DeleteProgress;

/// Never follow (or delete) reparse points; junctions need the raw bit.
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

/// One confirmed candidate and its size at scan time.
#[derive(Clone, Debug)]
pub(crate) struct CleanupDeleteItem {
    pub path: PathBuf,
    pub size: u64,
}

pub(crate) struct CleanupDeleteContext<'a> {
    pub items: Vec<CleanupDeleteItem>,
    pub permanent: bool,
    pub cutoff_unix: u64,
    /// Title of the job in the operations panel (e.g. "Clean up files — C:").
    pub label: String,
    pub hwnd: SendHwnd,
    pub result_sender: &'a std::sync::mpsc::Sender<FileOperationResult>,
    pub runtime: &'a Arc<CopyRuntime>,
}

enum CandidateStatus {
    AlreadyGone,
    Stale(&'static str),
    /// Safe to delete. `folder_bytes` is the folder size measured during
    /// revalidation (`None` for files).
    Ready {
        folder_bytes: Option<u64>,
    },
}

pub(crate) fn handle_cleanup_delete(context: CleanupDeleteContext<'_>) {
    let job = context
        .runtime
        .start_cleanup(context.label, context.permanent);
    let operation = job.operation.clone();
    let cancelled = || operation.progress.is_cancelled();
    let sizes: HashMap<PathBuf, u64> = context
        .items
        .iter()
        .map(|item| (item.path.clone(), item.size))
        .collect();
    let mut outcome = RunOutcome::new(context.result_sender, &job, context.permanent, sizes);
    outcome
        .progress()
        .total
        .store(context.items.len() as u64, Ordering::Relaxed);

    for (index, item) in context.items.iter().enumerate() {
        if cancelled() {
            for remaining in &context.items[index..] {
                outcome
                    .failed
                    .push((remaining.path.clone(), "cancelled".to_string()));
            }
            outcome.finish(true);
            return;
        }
        let path = &item.path;
        outcome.progress().set_current(Some(path));

        // Results are reported by the candidate path the UI knows; the
        // sanitized form is only used to operate.
        match super::sanitize_operation_path(path) {
            Err(error) => {
                log::warn!("[Cleanup] Path sanitization rejected an item: {error}");
                outcome.skip(path, "rejected".to_string());
            }
            Ok(safe_path) => {
                match evaluate_candidate(&safe_path, context.cutoff_unix, &cancelled) {
                    CandidateStatus::AlreadyGone => outcome.gone(path),
                    CandidateStatus::Stale(reason) => outcome.skip(path, reason.to_string()),
                    CandidateStatus::Ready { folder_bytes } => {
                        match delete_item(&safe_path, context.hwnd, context.permanent) {
                            Ok(()) => outcome.deleted(path),
                            Err(reason) => {
                                outcome.record_failure(path, &safe_path, reason, folder_bytes)
                            }
                        }
                    }
                }
            }
        }
    }

    outcome.finish(false);
}

/// Deletes one revalidated item. Recycling never falls back to a silent
/// permanent delete: unrecyclable items are reported instead.
fn delete_item(path: &Path, hwnd: SendHwnd, permanent: bool) -> Result<(), String> {
    use crate::infrastructure::windows::shell_operations::{
        delete_single_permanently_silent, recycle_single_item, RecycleSingleError,
    };
    if permanent {
        return delete_single_permanently_silent(path, hwnd.0)
            .map_err(|code| shell_failure_reason(code as u32));
    }
    recycle_single_item(path, hwnd.0).map_err(|error| match error {
        RecycleSingleError::NotRecyclable => "not_recyclable".to_string(),
        RecycleSingleError::Failed(code) => hresult_failure_reason(code.0 as u32),
    })
}

/// Skip reason for a failed `SHFileOperationW` delete (Win32 or legacy
/// `DE_*` code): common causes get readable reasons, the rest a hex code.
fn shell_failure_reason(code: u32) -> String {
    const ERROR_ACCESS_DENIED: u32 = 5;
    const ERROR_SHARING_VIOLATION: u32 = 32;
    const ERROR_LOCK_VIOLATION: u32 = 33;
    const DE_ACCESSDENIEDSRC: u32 = 0x78;
    match code {
        ERROR_ACCESS_DENIED | DE_ACCESSDENIEDSRC => "access_denied".to_string(),
        ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION => "in_use".to_string(),
        other => format!("shell_error_{other:#X}"),
    }
}

/// Skip reason for a failed `IFileOperation` recycle: Win32-wrapped HRESULTs
/// share the readable reasons of `shell_failure_reason`, and the copy
/// engine's own sharing violations (e.g. Explorer holding its thumbnail
/// cache open) and access-denied errors read the same way.
fn hresult_failure_reason(hresult: u32) -> String {
    use windows::Win32::UI::Shell::{
        COPYENGINE_E_ACCESS_DENIED_DEST, COPYENGINE_E_ACCESS_DENIED_SRC,
        COPYENGINE_E_SHARING_VIOLATION_DEST, COPYENGINE_E_SHARING_VIOLATION_SRC,
    };
    const FACILITY_WIN32_MASK: u32 = 0x8007_0000;
    let is = |codes: [windows::core::HRESULT; 2]| codes.iter().any(|code| code.0 as u32 == hresult);
    if is([
        COPYENGINE_E_SHARING_VIOLATION_SRC,
        COPYENGINE_E_SHARING_VIOLATION_DEST,
    ]) {
        return "in_use".to_string();
    }
    if is([
        COPYENGINE_E_ACCESS_DENIED_SRC,
        COPYENGINE_E_ACCESS_DENIED_DEST,
    ]) {
        return "access_denied".to_string();
    }
    if hresult & 0xFFFF_0000 == FACILITY_WIN32_MASK {
        let reason = shell_failure_reason(hresult & 0xFFFF);
        if !reason.starts_with("shell_error_") {
            return reason;
        }
    }
    format!("shell_error_{hresult:#010X}")
}

/// Accumulates a run's outcome, mirrors it into the panel job's counters,
/// and guarantees exactly one `CleanupDeleteCompleted` plus a finished panel
/// job: if the run panics, `Drop` reports what was done so far as aborted.
struct RunOutcome<'a> {
    sender: &'a std::sync::mpsc::Sender<FileOperationResult>,
    job: &'a CopyJob,
    permanent: bool,
    /// Scan-time sizes, for the freed-bytes total.
    sizes: HashMap<PathBuf, u64>,
    deleted_paths: Vec<PathBuf>,
    /// Items another process removed before the run reached them.
    already_gone: Vec<PathBuf>,
    failed: Vec<(PathBuf, String)>,
    /// Folders the shell removed only partly, with the bytes still left.
    partial_remaining: Vec<(PathBuf, u64)>,
    sent: bool,
}

impl<'a> RunOutcome<'a> {
    fn new(
        sender: &'a std::sync::mpsc::Sender<FileOperationResult>,
        job: &'a CopyJob,
        permanent: bool,
        sizes: HashMap<PathBuf, u64>,
    ) -> Self {
        Self {
            sender,
            job,
            permanent,
            sizes,
            deleted_paths: Vec::new(),
            already_gone: Vec::new(),
            failed: Vec::new(),
            partial_remaining: Vec::new(),
            sent: false,
        }
    }

    fn progress(&self) -> &DeleteProgress {
        self.job
            .operation
            .deletion
            .as_ref()
            .expect("cleanup jobs are deletion jobs")
    }

    fn deleted(&mut self, path: &Path) {
        if self.permanent {
            self.progress().removed();
        } else {
            self.progress().recycled();
        }
        self.deleted_paths.push(path.to_path_buf());
    }

    /// Already removed by someone else: not counted as this run's work, so
    /// it leaves the panel's expected total.
    fn gone(&mut self, path: &Path) {
        self.progress().total.fetch_sub(1, Ordering::Relaxed);
        self.already_gone.push(path.to_path_buf());
    }

    fn skip(&mut self, path: &Path, reason: String) {
        self.progress().failed();
        self.failed.push((path.to_path_buf(), reason));
    }

    /// Records a failed delete. The shell may have removed part of a folder
    /// (or all of it) before failing, so the item is re-checked; a folder is
    /// reported as partial only when it actually shrank from `folder_bytes`.
    /// `path` is the reported candidate path, `safe_path` its sanitized form.
    fn record_failure(
        &mut self,
        path: &Path,
        safe_path: &Path,
        reason: String,
        folder_bytes: Option<u64>,
    ) {
        if let Err(error) = std::fs::symlink_metadata(safe_path) {
            if error.kind() == std::io::ErrorKind::NotFound {
                self.deleted(path);
                return;
            }
        }
        if let Some(before) = folder_bytes {
            if let Some(remaining) =
                remaining_bytes(safe_path).filter(|remaining| *remaining < before)
            {
                self.partial_remaining.push((path.to_path_buf(), remaining));
            }
        }
        self.skip(path, reason);
    }

    fn finish(mut self, aborted: bool) {
        self.send(aborted);
    }

    fn send(&mut self, aborted: bool) {
        if self.sent {
            return;
        }
        self.sent = true;
        self.progress().set_current(None);
        let freed_bytes = CleanupRunSummary::deleted_bytes_from(&self.deleted_paths, &self.sizes)
            + CleanupRunSummary::partial_bytes_from(&self.partial_remaining, &self.sizes);
        let skipped = self.failed.len();
        let kind = if aborted {
            OutcomeKind::Cancelled
        } else if skipped > 0 {
            OutcomeKind::Failed
        } else {
            OutcomeKind::Completed
        };
        let message = match kind {
            OutcomeKind::Completed => None,
            OutcomeKind::Cancelled => Some(rust_i18n::t!("delete_engine.cancelled").to_string()),
            OutcomeKind::Failed => {
                Some(rust_i18n::t!("cleanup.panel_skipped", count = skipped).to_string())
            }
        };
        self.job.finish(Outcome {
            kind,
            message: message.map(OperationText::Plain),
        });
        let _ = self
            .sender
            .send(FileOperationResult::CleanupDeleteCompleted {
                deleted_paths: std::mem::take(&mut self.deleted_paths),
                already_gone: std::mem::take(&mut self.already_gone),
                failed: std::mem::take(&mut self.failed),
                partial_remaining: std::mem::take(&mut self.partial_remaining),
                freed_bytes,
                permanent: self.permanent,
                aborted,
            });
    }
}

impl Drop for RunOutcome<'_> {
    fn drop(&mut self) {
        if !self.sent {
            log::error!("[Cleanup] Delete run ended without completing; reporting it as aborted");
            self.send(true);
        }
    }
}

/// Bytes still inside a folder after a failed delete; `None` when it cannot
/// be fully measured (no partial credit is given then).
fn remaining_bytes(dir: &Path) -> Option<u64> {
    crate::infrastructure::cleanup_scan::measure_directory(dir, &|| false, u64::MAX)
        .map(|(size, _)| size)
}

/// Re-validates one scanned candidate at delete time.
fn evaluate_candidate(
    path: &Path,
    cutoff_unix: u64,
    cancelled: &dyn Fn() -> bool,
) -> CandidateStatus {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => CandidateStatus::AlreadyGone,
        Err(error) => {
            log::debug!("[Cleanup] '{}' unavailable: {}", path.display(), error);
            CandidateStatus::Stale("unavailable")
        }
        Ok(metadata) => {
            if metadata.file_type().is_symlink()
                || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            {
                return CandidateStatus::Stale("reparse_point");
            }
            if crate::infrastructure::cleanup_scan::last_activity_unix(&metadata) >= cutoff_unix {
                return CandidateStatus::Stale("modified_since_scan");
            }
            if !metadata.is_dir() {
                return CandidateStatus::Ready { folder_bytes: None };
            }
            match crate::infrastructure::cleanup_scan::measure_directory(
                path,
                cancelled,
                cutoff_unix,
            ) {
                Some((size, _)) => CandidateStatus::Ready {
                    folder_bytes: Some(size),
                },
                None if cancelled() => CandidateStatus::Stale("cancelled"),
                None => CandidateStatus::Stale("content_unverified"),
            }
        }
    }
}

#[cfg(test)]
mod tests;
