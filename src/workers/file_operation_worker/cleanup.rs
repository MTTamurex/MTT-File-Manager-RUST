//! Cleanup deletion handler
//!
//! Runs a confirmed cleanup as a regular deletion job of the operations panel
//! (progress, current item, minimize to the indicator, Cancel), like other
//! file deletions. Each item is still deleted on its own with revalidation.
//! Safety layers, in order:
//! 1. Pin the original parents before `sanitize_operation_path` can resolve
//!    them. A rejected path skips only that item.
//! 2. Every item is re-statted. Missing items are already gone. Links, changed
//!    items and unverifiable folders are skipped, including in any-age mode.
//! 3. Permanent removal uses the verified handles. Recycling refuses items
//!    the Shell could only delete permanently.

mod paths;
mod permanent;
mod recycle;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use super::{FileOperationResult, SendHwnd};
use crate::domain::cleanup::{CleanupCandidate, CleanupRunSummary, CleanupSkip};
use crate::infrastructure::cleanup_scan::{
    is_reparse_point, measure_entry, prepare_removal, CheckedEntry, LinkChanges, MeasureError,
};
use crate::infrastructure::copy_engine::{
    CopyJob, CopyRuntime, OperationText, Outcome, OutcomeKind,
};
use crate::infrastructure::delete_engine::permanent::FolderPins;
use crate::infrastructure::delete_engine::DeleteProgress;
use crate::infrastructure::windows::file_in_use::{self, is_lock_error};
use paths::{resolved_open_paths, validated_path};

pub(crate) struct CleanupDeleteContext<'a> {
    pub items: Vec<CleanupCandidate>,
    pub open_paths: Vec<PathBuf>,
    pub permanent: bool,
    pub cutoff_unix: Option<u64>,
    /// Title of the job in the operations panel (e.g. "Clean up files — C:").
    pub label: OperationText,
    pub hwnd: SendHwnd,
    pub result_sender: &'a std::sync::mpsc::Sender<FileOperationResult>,
    pub runtime: &'a Arc<CopyRuntime>,
}

#[derive(Clone, Debug)]
enum Rejection {
    Cancelled,
    AlreadyGone,
    LockedChild(PathBuf),
    Stale(&'static str),
}

pub(crate) fn handle_cleanup_delete(context: CleanupDeleteContext<'_>) {
    let job = context
        .runtime
        .start_cleanup(context.label, context.permanent, context.items.len());
    let cancelled = || job.operation.progress.is_cancelled();
    let sizes: HashMap<PathBuf, u64> = context
        .items
        .iter()
        .map(|item| (item.path.clone(), item.size))
        .collect();
    let mut outcome = RunOutcome::new(context.result_sender, &job, context.permanent, sizes);
    let mut pins = FolderPins::new();
    let mut removal = permanent::Removal::default();
    let mut pending = context.items.as_slice();
    let protected = resolved_open_paths(&context.open_paths, pending.first(), &cancelled);
    while let Some((item, rest)) = pending.split_first() {
        if cancelled() {
            break;
        }
        let path = &item.path;
        outcome.progress().set_current(Some(path));

        // Results are reported by the candidate path the UI knows; the
        // sanitized form is only used to operate.
        match validated_path(item, &mut pins) {
            Err(reason) => outcome.skip(path, reason.to_string()),
            Ok(None) => outcome.gone(path),
            Ok(Some(safe_path)) if protected.contains(&safe_path) => {
                outcome.skip(path, "open_panel".into());
            }
            Ok(Some(safe_path)) if !context.permanent => {
                if !outcome.recycle(item, &safe_path, context.cutoff_unix, context.hwnd) {
                    break;
                }
            }
            Ok(Some(safe_path)) => {
                if !outcome.remove_permanently(
                    item,
                    &safe_path,
                    context.cutoff_unix,
                    &mut removal,
                    &cancelled,
                ) {
                    break;
                }
            }
        }
        pending = rest;
    }

    outcome.finish(pending);
}

/// Common Win32 errors get readable reasons, the rest a hex code.
fn shell_failure_reason(code: u32) -> String {
    use windows::Win32::Foundation::ERROR_ACCESS_DENIED;
    match code {
        code if code == ERROR_ACCESS_DENIED.0 => "access_denied".to_string(),
        code if is_lock_error(code) => "in_use".to_string(),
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
    /// Reviewed sizes less bytes retained through other hard links.
    sizes: HashMap<PathBuf, u64>,
    deleted_paths: Vec<PathBuf>,
    /// Items another process removed before the run reached them.
    already_gone: Vec<PathBuf>,
    failed: Vec<CleanupSkip>,
    /// Partially removed folders, with the reviewed bytes still left.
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
        self.record_skip(CleanupSkip::new(path.to_owned(), reason));
    }

    fn record_skip(&mut self, mut item: CleanupSkip) {
        self.progress().failed();
        if item.reason == "in_use" {
            item.file_users = file_in_use::observe(item.locked_path());
        }
        self.failed.push(item);
    }

    /// Cancellation leaves this item in the pending list.
    fn rejected(&mut self, path: &Path, reason: Rejection) -> bool {
        match reason {
            Rejection::Cancelled => return false,
            Rejection::AlreadyGone => self.gone(path),
            Rejection::LockedChild(child) => {
                let mut skipped = CleanupSkip::new(path.to_owned(), "in_use");
                skipped.locked_child = Some(child);
                self.record_skip(skipped);
            }
            Rejection::Stale(reason) => self.skip(path, reason.into()),
        }
        true
    }

    fn partial(&mut self, path: &Path, remaining: u64) {
        self.progress().child_removed.store(true, Ordering::Relaxed);
        self.partial_remaining.push((path.to_path_buf(), remaining));
    }

    fn finish(mut self, pending: &[CleanupCandidate]) {
        // The detailed report includes cancelled items, but the dashboard
        // counts them as unprocessed, not as failed deletion attempts.
        self.failed.extend(
            pending
                .iter()
                .map(|item| CleanupSkip::new(item.path.clone(), "cancelled")),
        );
        self.send(!pending.is_empty());
    }

    fn send(&mut self, aborted: bool) {
        if self.sent {
            return;
        }
        self.sent = true;
        self.progress().set_current(None);
        let freed_bytes = CleanupRunSummary::deleted_bytes_from(&self.deleted_paths, &self.sizes)
            + CleanupRunSummary::partial_bytes_from(&self.partial_remaining, &self.sizes);
        let kind = if aborted {
            OutcomeKind::Cancelled
        } else if !self.failed.is_empty() {
            OutcomeKind::Failed
        } else {
            OutcomeKind::Completed
        };
        // Publish the list before the job becomes terminal. A later cleanup
        // can start while this card is still visible or minimized.
        let failed: Arc<[CleanupSkip]> = std::mem::take(&mut self.failed).into();
        self.progress()
            .set_cleanup_report(freed_bytes, failed.clone());
        self.job.finish(Outcome {
            kind,
            message: None,
        });
        let _ = self
            .sender
            .send(FileOperationResult::CleanupDeleteCompleted {
                deleted_paths: std::mem::take(&mut self.deleted_paths),
                already_gone: std::mem::take(&mut self.already_gone),
                failed,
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

/// Check the final component itself before letting the Shell parse a path.
fn candidate_metadata(
    path: &Path,
    reviewed: &CleanupCandidate,
) -> Result<std::fs::Metadata, Rejection> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(Rejection::AlreadyGone),
        Err(error) => Err(Rejection::Stale(match MeasureError::from(error) {
            MeasureError::InUse => "in_use",
            MeasureError::AccessDenied => "access_denied",
            _ => "unavailable",
        })),
        Ok(metadata) if is_reparse_point(&metadata) => Err(Rejection::Stale("reparse_point")),
        Ok(metadata) if metadata.is_dir() != reviewed.is_dir => {
            Err(Rejection::Stale("modified_since_scan"))
        }
        Ok(metadata) => Ok(metadata),
    }
}

/// Re-validates one scanned candidate at delete time.
fn revalidate(
    path: &Path,
    reviewed: &CleanupCandidate,
    cutoff_unix: Option<u64>,
    permanent: Option<&LinkChanges>,
    cancelled: &dyn Fn() -> bool,
) -> Result<CheckedEntry, Rejection> {
    let status = candidate_metadata(path, reviewed).and_then(|metadata| {
        let measurement = match permanent {
            Some(links) => prepare_removal(path, &metadata, cancelled, cutoff_unix, links),
            None => measure_entry(path, &metadata, cancelled, cutoff_unix),
        };
        match measurement {
            Ok(current)
                if current.size == reviewed.size
                    && current.metadata_stamp == reviewed.metadata_stamp =>
            {
                Ok(current.entry)
            }
            Err(MeasureError::InUse) => Err(Rejection::Stale("in_use")),
            Err(MeasureError::LockedChild(child)) => Err(Rejection::LockedChild(child)),
            Err(MeasureError::AccessDenied) => Err(Rejection::Stale("access_denied")),
            Err(MeasureError::Unverified) if reviewed.is_dir => {
                Err(Rejection::Stale("content_unverified"))
            }
            _ => Err(Rejection::Stale("modified_since_scan")),
        }
    });
    // Cancellation can arrive during metadata I/O or the last directory entry.
    // Recheck before the caller starts the removal.
    if cancelled() {
        Err(Rejection::Cancelled)
    } else {
        status
    }
}

#[cfg(test)]
mod tests;
