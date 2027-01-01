//! Worker thread for Windows Shell file operations.
//! Ensures COM is initialized as STA (COINIT_APARTMENTTHREADED) for correct shell behavior.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::HWND;

use crate::domain::cleanup::{CleanupCandidate, CleanupSkip};
use crate::domain::organizer_operation::OrganizerOperationId;
use crate::domain::organizer_rule::OrganizerConflictPolicy;
mod batch_outcome;
mod batch_rename;
mod cleanup;
mod clipboard_file;
mod folder_with_selection;
mod handlers;
#[cfg(test)]
mod link_path_tests;
mod message_pump;
mod native_copy;
mod native_delete;
mod native_move;
mod native_transfer;
mod recycle_restore;
mod search_delete;
mod shelf_report;
mod shell_transfers;
mod shortcuts;
mod undo_copies;
mod undo_deletes;
mod undo_moves;
mod undo_renames;

pub(crate) use native_delete::try_recycle_file;

use crate::infrastructure::copy_engine::OperationText;
use crate::infrastructure::diagnostic_logger::{diag_error, field_label};
use crate::infrastructure::security::{
    classify_shell_namespace_path, sanitize_item_path, sanitize_path_with_local_drive_fallback,
    sanitize_unc_path, validate_no_reparse_points, SecurityConfig, SecurityError,
};
use crate::infrastructure::windows::file_flags::WriteCompletion;
use crate::infrastructure::windows::ComScope;
use crate::workers::archive_extraction_worker::{ArchiveExtractionRequest, ExtractAllRequest};

pub enum FileOperationResult {
    /// A Shell handoff returned, not a transfer-completion notification. The
    /// external handler owns progress/errors; filesystem events update views.
    ShellTransferReturned {
        parent_folders: Vec<PathBuf>,
        clipboard_paste_token: Option<u64>,
        dispatch_failed: bool,
    },
    /// Generic notification that a file operation finished
    Finished,
    /// Operation finished, but a specific completion handler already updated the affected views.
    FinishedNoRefresh,
    /// Specifically for Recycle Bin operations to trigger targeted refresh
    RecycleBinChanged,
    /// Restore operation completed - original folders need refresh
    RestoreCompleted {
        parent_folders: Vec<PathBuf>,
    },
    /// Confirmed partial removals; must not run terminal refresh/cleanup.
    DeleteProgress {
        parent_folders: Vec<PathBuf>,
        deleted_paths: Vec<PathBuf>,
    },
    /// Delete operation completed - parent folders need refresh.
    DeleteCompleted {
        parent_folders: Vec<PathBuf>,
        deleted_paths: Vec<PathBuf>,
    },
    /// Move operation completed - source folder needs refresh in all tabs, dest needs reload if active
    MoveCompleted {
        source_folder: PathBuf,
        dest_folder: PathBuf,
        /// Original source path of the moved item.
        source_path: PathBuf,
        /// Destination path of the moved item (for write-activity cache clearing).
        moved_dest: Option<PathBuf>,
        completed_at: WriteCompletion,
    },
    /// Batch move completed - multiple source folders need refresh
    MoveBatchCompleted {
        source_folders: Vec<PathBuf>,
        dest_folder: PathBuf,
        /// The actual files/folders that were moved (for folder cover invalidation)
        moved_files: Vec<PathBuf>,
        /// Source/destination pairs whose destination was known to be unambiguous.
        known_moved_pairs: Vec<(PathBuf, PathBuf)>,
        /// A single root moved atomically without scanning its descendants.
        fast_moved_directory: Option<(PathBuf, PathBuf)>,
        /// Present only for a move dispatched by clipboard paste.
        clipboard_paste_token: Option<u64>,
        completed_at: WriteCompletion,
    },
    /// A background organizer move completed without allowing replacement of an existing file.
    OrganizerMoveStarted {
        operation_id: OrganizerOperationId,
        rule_id: i64,
        path: PathBuf,
        destination: PathBuf,
    },
    OrganizerMoveCompleted {
        operation_id: OrganizerOperationId,
        rule_id: i64,
        source_folder: PathBuf,
        dest_folder: PathBuf,
        source_path: PathBuf,
        moved_dest: PathBuf,
        destination_snapshot:
            crate::infrastructure::windows::shell_operations::OrganizerFileSnapshot,
        completed_at: WriteCompletion,
    },
    OrganizerMoveSkipped {
        operation_id: OrganizerOperationId,
        rule_id: i64,
        path: PathBuf,
        destination: PathBuf,
        conflict_id: Option<crate::domain::organizer_conflict::OrganizerConflictId>,
    },
    OrganizerMoveCancelled {
        operation_id: OrganizerOperationId,
        rule_id: i64,
        path: PathBuf,
    },
    OrganizerMoveFailed {
        operation_id: OrganizerOperationId,
        rule_id: i64,
        path: PathBuf,
        message: String,
    },
    OrganizerOperationRecovered {
        operation_id: OrganizerOperationId,
    },
    /// A copy or move started from the shelf finished, or was handed to
    /// another program.
    ShelfTransferSettled {
        token: u64,
        settlement: crate::app::shelf_state::ShelfSettlement,
    },
    /// Copy operation completed - dest folder needs reload if active
    CopyCompleted {
        dest_folder: PathBuf,
        /// Known exact destination files/folders (for write-activity cache clearing).
        copied_dests: Vec<PathBuf>,
        completed_at: WriteCompletion,
    },
    /// Keep the prepared listings attached to their own copy or move completion:
    /// results from different workers can interleave, even for the same target.
    MergedTransfer {
        directories: Vec<PathBuf>,
        completion: Box<FileOperationResult>,
    },
    /// Clipboard text or a picture became this new file.
    ClipboardFileCreated {
        path: PathBuf,
    },
    /// Partial output also needs a refresh, but only success can open a tab.
    ExtractionFinished {
        dest_folder: PathBuf,
        result: Result<Option<crate::app::dual_panel::ActivePanel>, String>,
    },
    /// Archive compression completed - dest folder needs reload if active
    CompressionCompleted {
        dest_folder: PathBuf,
        archive_path: PathBuf,
        completed_at: WriteCompletion,
    },
    /// Image conversion completed - dest folder needs reload if active.
    ImageConversionCompleted {
        dest_folder: PathBuf,
        converted_path: PathBuf,
        completed_at: WriteCompletion,
    },
    RenameCompleted {
        path: PathBuf,
        new_name: String,
        parent_folder: PathBuf,
    },
    RenameBatchProgress {
        completed: usize,
        total: usize,
        current_name: String,
    },
    RenameBatchCompleted {
        /// Number of items successfully renamed.
        count: usize,
        origin: crate::domain::undo::OperationOrigin,
    },
    /// A user operation finished and can be reversed with Undo.
    UndoRecorded(crate::domain::undo::UndoEntry),
    /// Undo moved this many items back to where they were.
    UndoMoveCompleted {
        count: usize,
    },
    /// Undo sent this many copies to the Recycle Bin.
    UndoCopyCompleted {
        count: usize,
    },
    /// Undo brought these items back from the Recycle Bin.
    UndoDeleteCompleted {
        restored: Vec<PathBuf>,
    },
    /// Undo removed the folder the app had created.
    UndoNewFolderCompleted,
    DriveRenameCompleted {
        drive_path: PathBuf,
        new_label: String,
    },
    DriveRenameFailed {
        drive_path: PathBuf,
        error: String,
        cancelled: bool,
    },
    /// A file operation failed or was cancelled by the user.
    OperationFailed {
        message: String,
    },
    ClipboardMoveFailed {
        token: u64,
        message: String,
    },
    /// Cleanup run finished (its progress is shown by the operations panel
    /// job). No generic Finished result follows — the cleanup handler owns
    /// its own lifecycle.
    CleanupDeleteCompleted {
        deleted_paths: Vec<PathBuf>,
        /// Items already removed by someone else: refreshed in views, but not
        /// counted as deleted or freed by this run.
        already_gone: Vec<PathBuf>,
        /// Shared with this run's result in the operations panel.
        failed: Arc<[CleanupSkip]>,
        /// Failed folders the shell removed only partly: (path, bytes left).
        partial_remaining: Vec<(PathBuf, u64)>,
        /// Bytes freed (or moved to the Recycle Bin), from scan-time sizes.
        freed_bytes: u64,
        permanent: bool,
        aborted: bool,
    },
}

impl FileOperationResult {
    fn with_merged_directories(self, directories: Vec<PathBuf>) -> Self {
        if directories.is_empty() {
            self
        } else {
            Self::MergedTransfer {
                directories: native_transfer::watcher_paths(directories),
                completion: Box::new(self),
            }
        }
    }
}

enum CompletionBehavior {
    SendFinished,
    SendFinishedNoRefresh,
    NoFinished,
}

/// Transparent wrapper for HWND to make it Send.
/// SAFETY: HWNDs are globally valid in Windows and can be used from any thread.
#[derive(Clone, Copy)]
pub(crate) struct SendHwnd(pub(crate) HWND);
unsafe impl Send for SendHwnd {}

#[derive(Clone, Default)]
pub(crate) struct OrganizerInFlightRegistry {
    paths: Arc<Mutex<HashSet<String>>>,
}

impl OrganizerInFlightRegistry {
    pub(crate) fn contains(&self, path_key: &str) -> bool {
        self.paths
            .lock()
            .is_ok_and(|paths| paths.contains(path_key))
    }

    pub(crate) fn try_acquire(&self, path_key: String) -> Option<OrganizerInFlightGuard> {
        self.try_acquire_many([path_key])
    }

    pub(crate) fn try_acquire_many(
        &self,
        path_keys: impl IntoIterator<Item = String>,
    ) -> Option<OrganizerInFlightGuard> {
        let mut path_keys = path_keys.into_iter().collect::<Vec<_>>();
        path_keys.sort_unstable();
        path_keys.dedup();
        let mut paths = self.paths.lock().ok()?;
        if path_keys.iter().any(|path_key| paths.contains(path_key)) {
            return None;
        }
        paths.extend(path_keys.iter().cloned());
        Some(OrganizerInFlightGuard {
            registry: self.clone(),
            path_keys,
        })
    }
}

pub(crate) struct OrganizerInFlightGuard {
    registry: OrganizerInFlightRegistry,
    path_keys: Vec<String>,
}

impl Drop for OrganizerInFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut paths) = self.registry.paths.lock() {
            for path_key in &self.path_keys {
                paths.remove(path_key);
            }
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct OrganizerUndoExemptionRegistry {
    paths: Arc<
        Mutex<
            HashMap<
                String,
                crate::infrastructure::windows::shell_operations::OrganizerFileSnapshot,
            >,
        >,
    >,
}

pub(crate) enum OrganizerUndoExemptionStatus {
    Suppressed,
    Removed,
    Missing,
}

impl OrganizerUndoExemptionRegistry {
    pub(crate) fn new(
        exemptions: impl IntoIterator<
            Item = (
                PathBuf,
                crate::infrastructure::windows::shell_operations::OrganizerFileSnapshot,
            ),
        >,
    ) -> Self {
        Self {
            paths: Arc::new(Mutex::new(
                exemptions
                    .into_iter()
                    .map(|(path, snapshot)| (organizer_path_key(&path), snapshot))
                    .collect(),
            )),
        }
    }

    pub(crate) fn insert(
        &self,
        path: &Path,
        snapshot: crate::infrastructure::windows::shell_operations::OrganizerFileSnapshot,
    ) {
        if let Ok(mut paths) = self.paths.lock() {
            paths.insert(organizer_path_key(path), snapshot);
        }
    }

    pub(crate) fn check(
        &self,
        path: &Path,
        snapshot: crate::infrastructure::windows::shell_operations::OrganizerFileSnapshot,
    ) -> OrganizerUndoExemptionStatus {
        let key = organizer_path_key(path);
        let Ok(mut paths) = self.paths.lock() else {
            return OrganizerUndoExemptionStatus::Missing;
        };
        match paths.get(&key) {
            Some(expected) if *expected == snapshot => OrganizerUndoExemptionStatus::Suppressed,
            Some(_) => {
                paths.remove(&key);
                OrganizerUndoExemptionStatus::Removed
            }
            None => OrganizerUndoExemptionStatus::Missing,
        }
    }
}

fn organizer_path_key(path: &Path) -> String {
    let normalized = path
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    if let Some(stripped) = normalized.strip_prefix(r"\\?\unc\") {
        return format!(r"\\{stripped}");
    }
    normalized
        .strip_prefix(r"\\?\")
        .or_else(|| normalized.strip_prefix(r"\\.\"))
        .unwrap_or(&normalized)
        .to_string()
}

/// Requests that can be sent to the file operation worker.
#[allow(dead_code)] // Copy/Move variants intentionally kept for single-file operations
pub(crate) enum FileOperationRequest {
    ExtractAll(ExtractAllRequest),
    SearchDelete {
        paths: Vec<PathBuf>,
        permanently: bool,
        hwnd: SendHwnd,
    },
    Delete {
        paths: Vec<PathBuf>,
        hwnd: SendHwnd,
    },
    Rename {
        path: PathBuf,
        new_name: String,
        hwnd: SendHwnd,
    },
    RenameBatch {
        renames: Vec<(PathBuf, String)>,
        hwnd: SendHwnd,
    },
    /// Gives renamed items their previous names back, each only while it is
    /// still the item that was renamed.
    UndoRename {
        items: Vec<crate::domain::undo::RenamedItem>,
        hwnd: SendHwnd,
    },
    Copy {
        path: PathBuf,
        dest_folder: PathBuf,
        hwnd: SendHwnd,
    },
    Move {
        path: PathBuf,
        dest_folder: PathBuf,
        hwnd: SendHwnd,
    },
    /// Move one regular file without replacing an existing destination file.
    OrganizerMove {
        path: PathBuf,
        dest_folder: PathBuf,
        /// Exact destination path for Undo, whose filename may differ from the source filename.
        destination_path: Option<PathBuf>,
        operation_id: OrganizerOperationId,
        rule_id: i64,
        conflict_policy: OrganizerConflictPolicy,
        activation: std::sync::Arc<std::sync::atomic::AtomicBool>,
        expected_snapshot: crate::infrastructure::windows::shell_operations::OrganizerFileSnapshot,
        /// Undo must fail on a destination race instead of creating a new conflict.
        is_undo: bool,
        undo_exemptions: OrganizerUndoExemptionRegistry,
        in_flight: OrganizerInFlightGuard,
        app_state_db: Arc<crate::infrastructure::app_state_db::AppStateDb>,
        shutdown: Arc<std::sync::atomic::AtomicBool>,
    },
    /// Batch copy: all files in a single Shell operation (single progress dialog)
    CopyBatch {
        paths: Vec<PathBuf>,
        dest_folder: PathBuf,
        hwnd: SendHwnd,
        /// Present only for a copy started from the shelf.
        shelf_token: Option<u64>,
    },
    CreateShortcuts {
        paths: Vec<PathBuf>,
        dest_folder: PathBuf,
    },
    /// Clipboard text or picture written as a new file in `dest_folder`.
    PasteClipboardAsFile {
        dest_folder: PathBuf,
    },
    /// The reply unblocks the name editor as soon as creation succeeds or fails.
    FolderWithSelection {
        paths: Vec<PathBuf>,
        name: String,
        hwnd: SendHwnd,
        reply: std::sync::mpsc::Sender<Result<(), String>>,
    },
    /// Batch move: all files in a single Shell operation (single progress dialog)
    MoveBatch {
        paths: Vec<PathBuf>,
        dest_folder: PathBuf,
        hwnd: SendHwnd,
        clipboard_paste_token: Option<u64>,
        /// Present only for a move started from the shelf.
        shelf_token: Option<u64>,
    },
    RestoreFromRecycleBin {
        items: Vec<(PathBuf, PathBuf)>,
    },
    /// Moves recorded items back. Never replaces an item and never records a
    /// new undo entry.
    UndoMove {
        items: Vec<crate::domain::undo::MovedItem>,
        created_folder: Option<(PathBuf, crate::domain::undo::FileIdentity)>,
    },
    /// Sends recorded copies to the Recycle Bin when nothing in them changed
    /// since `finished_at`. Never deletes anything for good.
    UndoCopy {
        items: Vec<crate::domain::undo::CopiedItem>,
        finished_at: std::time::SystemTime,
        hwnd: SendHwnd,
    },
    /// Brings recycled items back to their original paths. Never replaces an
    /// item.
    UndoDelete {
        items: Vec<crate::domain::undo::RecycledItem>,
    },
    /// Removes a folder the app created, only if it is still the same folder
    /// and empty.
    UndoNewFolder {
        path: PathBuf,
        identity: crate::domain::undo::FileIdentity,
    },
    DeletePermanently {
        physical_paths: Vec<PathBuf>,
        hwnd: SendHwnd,
    },
    EmptyRecycleBin {
        hwnd: SendHwnd,
    },
    /// Show Windows Properties dialog for a set of paths.
    /// Fire-and-forget: SHObjectProperties opens a modeless dialog.
    ShowProperties {
        paths: Vec<PathBuf>,
        hwnd: SendHwnd,
    },
    /// Cleanup run: silent per-item deletes with per-item stale validation,
    /// shown as a deletion job in the operations panel. Finishes with
    /// `CleanupDeleteCompleted` (no generic Finished follows).
    CleanupDelete {
        items: Vec<CleanupCandidate>,
        /// Physical aliases are resolved off the UI thread.
        open_paths: Vec<PathBuf>,
        permanent: bool,
        /// Optional age limit, independent of the per-item metadata checks.
        cutoff_unix: Option<u64>,
        label: OperationText,
        hwnd: SendHwnd,
    },
}

impl FileOperationRequest {
    fn organizer_operation_context(
        &self,
    ) -> Option<(
        OrganizerOperationId,
        i64,
        PathBuf,
        Arc<crate::infrastructure::app_state_db::AppStateDb>,
    )> {
        match self {
            Self::OrganizerMove {
                operation_id,
                rule_id,
                path,
                app_state_db,
                ..
            } => Some((
                *operation_id,
                *rule_id,
                path.clone(),
                Arc::clone(app_state_db),
            )),
            _ => None,
        }
    }

    fn clipboard_paste_token(&self) -> Option<u64> {
        match self {
            Self::MoveBatch {
                clipboard_paste_token,
                ..
            } => *clipboard_paste_token,
            _ => None,
        }
    }

    // Helper to wrap HWND
    pub fn search_delete(paths: Vec<PathBuf>, permanently: bool, hwnd: HWND) -> Self {
        Self::SearchDelete {
            paths,
            permanently,
            hwnd: SendHwnd(hwnd),
        }
    }
    pub fn delete(paths: Vec<PathBuf>, hwnd: HWND) -> Self {
        Self::Delete {
            paths,
            hwnd: SendHwnd(hwnd),
        }
    }
    pub fn delete_permanently(paths: Vec<PathBuf>, hwnd: HWND) -> Self {
        Self::DeletePermanently {
            physical_paths: paths,
            hwnd: SendHwnd(hwnd),
        }
    }
    pub fn rename(path: PathBuf, new_name: String, hwnd: HWND) -> Self {
        Self::Rename {
            path,
            new_name,
            hwnd: SendHwnd(hwnd),
        }
    }
    pub fn rename_batch(renames: Vec<(PathBuf, String)>, hwnd: HWND) -> Self {
        Self::RenameBatch {
            renames,
            hwnd: SendHwnd(hwnd),
        }
    }
    /// Gives renamed items their previous names back without recording a new undo entry.
    pub fn undo_rename(items: Vec<crate::domain::undo::RenamedItem>, hwnd: HWND) -> Self {
        Self::UndoRename {
            items,
            hwnd: SendHwnd(hwnd),
        }
    }
    pub fn copy_batch(paths: Vec<PathBuf>, dest_folder: PathBuf, hwnd: HWND) -> Self {
        Self::CopyBatch {
            paths,
            dest_folder,
            hwnd: SendHwnd(hwnd),
            shelf_token: None,
        }
    }
    pub fn move_batch(paths: Vec<PathBuf>, dest_folder: PathBuf, hwnd: HWND) -> Self {
        Self::MoveBatch {
            paths,
            dest_folder,
            hwnd: SendHwnd(hwnd),
            clipboard_paste_token: None,
            shelf_token: None,
        }
    }
    /// Asks a batch copy or move to report its result to the shelf. Other
    /// requests are returned unchanged.
    pub fn with_shelf_token(mut self, token: u64) -> Self {
        if let Self::CopyBatch { shelf_token, .. } | Self::MoveBatch { shelf_token, .. } = &mut self
        {
            *shelf_token = Some(token);
        }
        self
    }
    pub fn clipboard_move_batch(
        paths: Vec<PathBuf>,
        dest_folder: PathBuf,
        hwnd: HWND,
        clipboard_paste_token: u64,
    ) -> Self {
        Self::MoveBatch {
            paths,
            dest_folder,
            hwnd: SendHwnd(hwnd),
            clipboard_paste_token: Some(clipboard_paste_token),
            shelf_token: None,
        }
    }
    pub fn show_properties(paths: Vec<PathBuf>, hwnd: HWND) -> Self {
        Self::ShowProperties {
            paths,
            hwnd: SendHwnd(hwnd),
        }
    }
    pub(crate) fn cleanup_delete(
        items: Vec<CleanupCandidate>,
        open_paths: Vec<PathBuf>,
        permanent: bool,
        cutoff_unix: Option<u64>,
        label: OperationText,
        hwnd: HWND,
    ) -> Self {
        Self::CleanupDelete {
            items,
            open_paths,
            permanent,
            cutoff_unix,
            label,
            hwnd: SendHwnd(hwnd),
        }
    }

    /// Replaces the HWND in all variants that carry one.
    /// Used by the worker thread to substitute the UI-thread HWND with a
    /// worker-thread proxy HWND, ensuring Shell progress dialogs are owned by
    /// a window on the SAME thread as the `SHFileOperationW` call.
    /// This avoids cross-thread `SendMessage` marshaling that can cause
    /// UI thread starvation and total app freeze during long file operations.
    fn substitute_hwnd(self, hwnd: SendHwnd) -> Self {
        match self {
            Self::Delete { paths, .. } => Self::Delete { paths, hwnd },
            Self::SearchDelete {
                paths, permanently, ..
            } => Self::SearchDelete {
                paths,
                permanently,
                hwnd,
            },
            Self::Rename { path, new_name, .. } => Self::Rename {
                path,
                new_name,
                hwnd,
            },
            Self::RenameBatch { renames, .. } => Self::RenameBatch { renames, hwnd },
            Self::UndoRename { items, .. } => Self::UndoRename { items, hwnd },
            Self::Copy {
                path, dest_folder, ..
            } => Self::Copy {
                path,
                dest_folder,
                hwnd,
            },
            Self::Move {
                path, dest_folder, ..
            } => Self::Move {
                path,
                dest_folder,
                hwnd,
            },
            Self::OrganizerMove {
                path,
                dest_folder,
                destination_path,
                operation_id,
                rule_id,
                conflict_policy,
                activation,
                expected_snapshot,
                is_undo,
                undo_exemptions,
                in_flight,
                app_state_db,
                shutdown,
            } => Self::OrganizerMove {
                path,
                dest_folder,
                destination_path,
                operation_id,
                rule_id,
                conflict_policy,
                activation,
                expected_snapshot,
                is_undo,
                undo_exemptions,
                in_flight,
                app_state_db,
                shutdown,
            },
            Self::CopyBatch {
                paths,
                dest_folder,
                shelf_token,
                ..
            } => Self::CopyBatch {
                paths,
                dest_folder,
                hwnd,
                shelf_token,
            },
            Self::MoveBatch {
                paths,
                dest_folder,
                clipboard_paste_token,
                shelf_token,
                ..
            } => Self::MoveBatch {
                paths,
                dest_folder,
                hwnd,
                clipboard_paste_token,
                shelf_token,
            },
            Self::RestoreFromRecycleBin { items } => Self::RestoreFromRecycleBin { items },
            Self::CreateShortcuts { paths, dest_folder } => {
                Self::CreateShortcuts { paths, dest_folder }
            }
            Self::PasteClipboardAsFile { dest_folder } => {
                Self::PasteClipboardAsFile { dest_folder }
            }
            Self::FolderWithSelection {
                paths, name, reply, ..
            } => Self::FolderWithSelection {
                paths,
                name,
                hwnd,
                reply,
            },
            Self::DeletePermanently { physical_paths, .. } => Self::DeletePermanently {
                physical_paths,
                hwnd,
            },
            Self::EmptyRecycleBin { .. } => Self::EmptyRecycleBin { hwnd },
            Self::ExtractAll(_) | Self::UndoMove { .. } => self,
            Self::UndoDelete { items } => Self::UndoDelete { items },
            Self::UndoNewFolder { path, identity } => Self::UndoNewFolder { path, identity },
            Self::UndoCopy {
                items, finished_at, ..
            } => Self::UndoCopy {
                items,
                finished_at,
                hwnd,
            },
            Self::ShowProperties { paths, hwnd } => Self::ShowProperties { paths, hwnd },
            Self::CleanupDelete {
                items,
                open_paths,
                permanent,
                cutoff_unix,
                label,
                ..
            } => Self::CleanupDelete {
                items,
                open_paths,
                permanent,
                cutoff_unix,
                label,
                hwnd,
            },
        }
    }
}

fn operation_security_config() -> SecurityConfig {
    // Only allow drives that are actually mounted, detected via GetLogicalDrives().
    let mask = crate::infrastructure::windows::get_logical_drives_bitmask();
    let allowed_drives = if mask != 0 {
        (0u8..26)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| format!("{}:", (b'A' + i) as char))
            .collect()
    } else {
        vec!["C:".to_string()]
    };
    SecurityConfig {
        allowed_drives,
        // Windows commonly uses junctions/reparse points in valid user paths.
        allow_symlinks: true,
        ..SecurityConfig::default()
    }
}

fn is_explicit_shell_namespace_path(path: &Path) -> bool {
    classify_shell_namespace_path(path).is_some()
}

fn should_bypass_sanitization(path: &Path) -> bool {
    // Only explicit shell namespace identifiers bypass sanitization.
    // Archive-like filesystem paths no longer bypass validation.
    is_explicit_shell_namespace_path(path)
}

/// Returns true for UNC network paths that need lightweight validation
/// instead of full drive-based sanitization.
fn is_unc_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    if !s.starts_with(r"\\") {
        return false;
    }
    // \\?\C:\... is a local verbatim path, NOT UNC — handle via normal sanitization.
    // \\?\UNC\server\share is a verbatim UNC path.
    // \\server\share is a standard UNC path.
    match s.strip_prefix(r"\\?\") {
        Some(rest) => rest.starts_with("UNC\\"),
        None => true,
    }
}

type LocalPathCheck = fn(&Path, &SecurityConfig) -> Result<PathBuf, SecurityError>;

/// Validates a path the operation acts on. A selected junction or link stays
/// the link: resolving it would act on the real folder it points to.
fn sanitize_operation_path(path: &Path) -> Result<PathBuf, String> {
    sanitize_operation_path_with(path, sanitize_item_path)
}

/// Validates a folder that items are placed into. Resolving a junction here
/// places them in the same folder, and the copy engine refuses link ancestors.
fn sanitize_destination_folder(path: &Path) -> Result<PathBuf, String> {
    sanitize_operation_path_with(path, sanitize_path_with_local_drive_fallback)
}

fn sanitize_operation_path_with(path: &Path, local: LocalPathCheck) -> Result<PathBuf, String> {
    if should_bypass_sanitization(path) {
        return Ok(path.to_path_buf());
    }
    if is_device_namespace_path(path) {
        return Err("Device namespace paths are not valid file operation paths".to_string());
    }
    if is_unc_path(path) {
        return sanitize_unc_path(path).map_err(|e| e.to_string());
    }

    local(path, &operation_security_config())
        .map_err(|e| format!("Security validation failed for '{}': {}", path.display(), e))
}

pub(crate) fn sanitize_organizer_path(path: &Path) -> Result<PathBuf, String> {
    if should_bypass_sanitization(path) {
        return Err("Shell namespace paths are not valid organizer paths".to_string());
    }
    if is_device_namespace_path(path) {
        return Err("Device namespace paths are not valid organizer paths".to_string());
    }
    validate_no_reparse_points(path).map_err(|error| error.to_string())?;
    if is_unc_path(path) {
        return sanitize_unc_path(path).map_err(|e| e.to_string());
    }

    let mut config = operation_security_config();
    config.allow_symlinks = false;
    sanitize_path_with_local_drive_fallback(path, &config).map_err(|e| {
        format!(
            "Organizer path validation failed for '{}': {}",
            path.display(),
            e
        )
    })
}

fn is_device_namespace_path(path: &Path) -> bool {
    path.to_string_lossy().starts_with(r"\\.\")
}

fn sanitize_operation_paths(paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    paths.iter().map(|p| sanitize_operation_path(p)).collect()
}

/// Number of concurrent shell file operation workers.
///
/// Each worker owns its own STA COM apartment and proxy window, so a
/// long-running transfer (e.g. a multi-hour `IFileOperation` copy) can no
/// longer block unrelated operations such as deletes or renames.
const FILE_OPERATION_WORKERS: usize = 4;

/// Starts the file operation worker pool.
///
/// The request channel must be shared (multi-consumer) because requests are
/// pulled concurrently by all workers; each operation then runs on its own
/// thread until completion.
pub(crate) fn start_file_operation_worker(
    receiver: Arc<crossbeam_channel::Receiver<FileOperationRequest>>,
    result_sender: std::sync::mpsc::Sender<FileOperationResult>,
    archive_extract_sender: std::sync::mpsc::Sender<ArchiveExtractionRequest>,
    copy_runtime: Arc<crate::infrastructure::copy_engine::CopyRuntime>,
) {
    let work_queue = message_pump::WorkQueue::start(receiver);
    for worker_id in 0..FILE_OPERATION_WORKERS {
        let work_queue = work_queue.clone();
        let result_sender = result_sender.clone();
        let archive_extract_sender = archive_extract_sender.clone();
        let copy_runtime = copy_runtime.clone();
        let spawn_result = crate::spawn_named(&format!("file-op-worker-{worker_id}"), move || {
            run_file_operation_loop(
                work_queue,
                result_sender,
                archive_extract_sender,
                copy_runtime,
            );
        });

        if let Err(error) = spawn_result {
            log::error!(
                "[FileOpWorker] failed to spawn worker thread {worker_id}: {}",
                error
            );
            diag_error("file_operation_worker", "spawn_failed", &[]);
        }
    }
}

fn run_file_operation_loop(
    work_queue: message_pump::WorkQueue,
    result_sender: std::sync::mpsc::Sender<FileOperationResult>,
    archive_extract_sender: std::sync::mpsc::Sender<ArchiveExtractionRequest>,
    copy_runtime: Arc<crate::infrastructure::copy_engine::CopyRuntime>,
) {
    // Initialize COM as Single-Threaded Apartment (STA)
    // RAII guard ensures CoUninitialize even on panic.
    let _com = ComScope::sta();
    let _ole = crate::infrastructure::windows::shell_transfer::OleScope::initialize().ok();

    // Create a proxy HWND ON THE WORKER THREAD so that Shell progress
    // dialogs (shown by SHFileOperationW / IFileOperation) are owned by a
    // window on the SAME thread as the blocking call.
    //
    // Previously the proxy HWND was created on the UI thread and passed
    // to the worker.  When SHFileOperationW disabled that cross-thread
    // owner via EnableWindow(), Windows marshaled the WM_ENABLE message
    // to the UI thread with SendMessage.  If the UI thread was busy
    // rendering, the worker blocked — but more critically, the Shell's
    // internal modal message loop could re-enter the UI thread's message
    // pump and cause the entire window to freeze (total UI lockup for
    // the duration of the file operation).
    //
    // With a same-thread proxy, EnableWindow is a direct call (no
    // cross-thread marshaling) and the Shell's modal loop stays entirely
    // on the worker thread.
    let worker_proxy_hwnd =
        crate::infrastructure::windows::shell_operations::create_shell_op_proxy_window();
    if worker_proxy_hwnd.is_none() {
        log::warn!(
            "[FileOpWorker] Proxy window creation failed on worker thread; \
                 falling back to caller-provided HWND (may cause UI freeze)"
        );
    }

    work_queue.register_current_thread();
    while let Some(request) = work_queue.receive() {
        // Substitute the UI-thread HWND with the worker-thread proxy.
        // Falls back to the original HWND if proxy creation failed.
        let request = match worker_proxy_hwnd {
            Some(proxy) => request.substitute_hwnd(SendHwnd(proxy)),
            None => request,
        };
        let clipboard_paste_token = request.clipboard_paste_token();
        let shelf_report = shelf_report::ShelfReport::for_request(&request);
        let mut copy_clean = None;
        let organizer_operation = request.organizer_operation_context();
        let is_organizer_operation = organizer_operation.is_some();
        // A cleanup run reports its own completion, also on panic (its
        // outcome guard sends CleanupDeleteCompleted while unwinding).
        let is_cleanup_delete = matches!(request, FileOperationRequest::CleanupDelete { .. });

        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if let Some(clean) = native_copy::try_handle(&request, &result_sender, &copy_runtime) {
                copy_clean = Some(clean);
                return CompletionBehavior::SendFinishedNoRefresh;
            }
            if native_move::try_handle(&request, &result_sender, &copy_runtime) {
                return CompletionBehavior::SendFinishedNoRefresh;
            }
            if native_delete::try_handle(&request, &result_sender, &copy_runtime) {
                return CompletionBehavior::SendFinishedNoRefresh;
            }
            if shell_transfers::try_delegate(&request, &result_sender) {
                return CompletionBehavior::NoFinished;
            }
            match request {
                FileOperationRequest::ExtractAll(mut request) => {
                    request.archive = match sanitize_operation_path(&request.archive) {
                        Ok(archive) => archive,
                        Err(message) => {
                            let _ = result_sender
                                .send(FileOperationResult::OperationFailed { message });
                            return CompletionBehavior::SendFinishedNoRefresh;
                        }
                    };
                    // The destination can be new. OutputTree validates it and
                    // opens its leaf relative to the parent without following links.
                    if archive_extract_sender
                        .send(ArchiveExtractionRequest::ExtractAll(request))
                        .is_ok()
                    {
                        return CompletionBehavior::NoFinished;
                    }
                    let _ = result_sender.send(FileOperationResult::OperationFailed {
                        message: rust_i18n::t!("operations.error_worker_unavailable").to_string(),
                    });
                    return CompletionBehavior::SendFinishedNoRefresh;
                }
                FileOperationRequest::SearchDelete {
                    paths,
                    permanently,
                    hwnd,
                } => {
                    search_delete::handle(paths, permanently, hwnd, &result_sender);
                    return CompletionBehavior::SendFinishedNoRefresh;
                }
                FileOperationRequest::Delete { paths, hwnd } => {
                    handlers::handle_delete(paths, hwnd, &result_sender);
                }
                FileOperationRequest::Rename {
                    path,
                    new_name,
                    hwnd,
                } => {
                    handlers::handle_rename(path, new_name, hwnd, &result_sender);
                }
                FileOperationRequest::RenameBatch { renames, hwnd } => {
                    batch_rename::handle_rename_batch(
                        renames,
                        hwnd,
                        crate::domain::undo::OperationOrigin::User,
                        &result_sender,
                    );
                    return CompletionBehavior::SendFinishedNoRefresh;
                }
                FileOperationRequest::UndoRename { items, hwnd } => {
                    undo_renames::handle_undo_rename(items, hwnd, &result_sender);
                    return CompletionBehavior::SendFinishedNoRefresh;
                }
                FileOperationRequest::Copy {
                    path,
                    dest_folder,
                    hwnd,
                } => {
                    let completion = handlers::handle_copy(
                        path,
                        dest_folder,
                        hwnd,
                        &result_sender,
                        &archive_extract_sender,
                    );
                    // handle_copy_completed already reloads the destination view.
                    return match completion {
                        handlers::HandlerCompletion::CompletedSynchronously => {
                            CompletionBehavior::SendFinishedNoRefresh
                        }
                        handlers::HandlerCompletion::DispatchedAsync => {
                            CompletionBehavior::NoFinished
                        }
                    };
                }
                FileOperationRequest::Move {
                    path,
                    dest_folder,
                    hwnd,
                } => {
                    let completion = handlers::handle_move(
                        path,
                        dest_folder,
                        hwnd,
                        &result_sender,
                        &archive_extract_sender,
                    );
                    // handle_move_completed already reloads source + dest views.
                    return match completion {
                        handlers::HandlerCompletion::CompletedSynchronously => {
                            CompletionBehavior::SendFinishedNoRefresh
                        }
                        handlers::HandlerCompletion::DispatchedAsync => {
                            CompletionBehavior::NoFinished
                        }
                    };
                }
                FileOperationRequest::OrganizerMove {
                    path,
                    dest_folder,
                    destination_path,
                    operation_id,
                    rule_id,
                    conflict_policy,
                    activation,
                    expected_snapshot,
                    is_undo,
                    undo_exemptions,
                    in_flight,
                    app_state_db,
                    shutdown,
                } => {
                    let destination = destination_path.clone().unwrap_or_else(|| {
                        path.file_name()
                            .map_or_else(|| dest_folder.clone(), |name| dest_folder.join(name))
                    });
                    let _ = result_sender.send(FileOperationResult::OrganizerMoveStarted {
                        operation_id,
                        rule_id,
                        path: path.clone(),
                        destination,
                    });
                    handlers::handle_organizer_move(
                        path,
                        dest_folder,
                        handlers::OrganizerMoveContext {
                            operation: (operation_id, rule_id),
                            lifecycle: (activation, shutdown),
                            destination_path,
                            expected_snapshot,
                            conflict_policy,
                            is_undo,
                            undo_exemptions: &undo_exemptions,
                            app_state_db: &app_state_db,
                            result_sender: &result_sender,
                        },
                    );
                    drop(in_flight);
                    return CompletionBehavior::NoFinished;
                }
                FileOperationRequest::CopyBatch {
                    paths,
                    dest_folder,
                    hwnd,
                    ..
                } => {
                    let completion = handlers::handle_copy_batch(
                        paths,
                        dest_folder,
                        hwnd,
                        &result_sender,
                        &archive_extract_sender,
                        &mut copy_clean,
                    );
                    // handle_copy_completed already reloads the destination view.
                    return match completion {
                        handlers::HandlerCompletion::CompletedSynchronously => {
                            CompletionBehavior::SendFinishedNoRefresh
                        }
                        handlers::HandlerCompletion::DispatchedAsync => {
                            CompletionBehavior::NoFinished
                        }
                    };
                }
                FileOperationRequest::CreateShortcuts { paths, dest_folder } => {
                    shortcuts::create_shortcuts(paths, dest_folder, &result_sender);
                    return CompletionBehavior::SendFinishedNoRefresh;
                }
                FileOperationRequest::PasteClipboardAsFile { dest_folder } => {
                    clipboard_file::paste(dest_folder, &result_sender);
                    return CompletionBehavior::SendFinishedNoRefresh;
                }
                FileOperationRequest::FolderWithSelection {
                    paths,
                    name,
                    hwnd,
                    reply,
                } => {
                    return folder_with_selection::handle(
                        paths,
                        &name,
                        hwnd,
                        reply,
                        &result_sender,
                        &archive_extract_sender,
                        &copy_runtime,
                    );
                }
                FileOperationRequest::MoveBatch {
                    paths,
                    dest_folder,
                    hwnd,
                    clipboard_paste_token,
                    ..
                } => {
                    let completion = handlers::handle_move_batch(
                        paths,
                        dest_folder,
                        hwnd,
                        clipboard_paste_token,
                        &result_sender,
                        &archive_extract_sender,
                    );
                    // handle_move_batch_completed already reloads source + dest views.
                    return match completion {
                        handlers::HandlerCompletion::CompletedSynchronously => {
                            CompletionBehavior::SendFinishedNoRefresh
                        }
                        handlers::HandlerCompletion::DispatchedAsync => {
                            CompletionBehavior::NoFinished
                        }
                    };
                }
                FileOperationRequest::RestoreFromRecycleBin { items } => {
                    recycle_restore::handle_restore_from_recycle_bin(items, &result_sender);
                }
                FileOperationRequest::UndoMove {
                    items,
                    created_folder,
                } => {
                    folder_with_selection::undo_move(items, created_folder, &result_sender);
                    // MoveBatchCompleted already refreshed the affected views.
                    return CompletionBehavior::SendFinishedNoRefresh;
                }
                FileOperationRequest::UndoCopy {
                    items,
                    finished_at,
                    hwnd,
                } => {
                    undo_copies::handle_undo_copy(items, finished_at, hwnd, &result_sender);
                    // DeleteCompleted already refreshed the affected views.
                    return CompletionBehavior::SendFinishedNoRefresh;
                }
                FileOperationRequest::UndoDelete { items } => {
                    undo_deletes::handle_undo_delete(items, &result_sender);
                    // RestoreCompleted already refreshed the affected views.
                    return CompletionBehavior::SendFinishedNoRefresh;
                }
                FileOperationRequest::UndoNewFolder { path, identity } => {
                    undo_deletes::handle_undo_new_folder(&path, identity, &result_sender);
                    // DeleteCompleted already refreshed the affected views.
                    return CompletionBehavior::SendFinishedNoRefresh;
                }
                FileOperationRequest::DeletePermanently {
                    physical_paths,
                    hwnd,
                } => handlers::handle_delete_permanently(physical_paths, hwnd, &result_sender),
                FileOperationRequest::EmptyRecycleBin { .. } => {
                    unreachable!("EmptyRecycleBin requests are handled by native_delete")
                }
                FileOperationRequest::ShowProperties { paths, hwnd } => {
                    handlers::handle_show_properties(paths, hwnd);
                    // No Finished message — fire-and-forget, dialog manages itself
                    return CompletionBehavior::NoFinished;
                }
                FileOperationRequest::CleanupDelete {
                    items,
                    open_paths,
                    permanent,
                    cutoff_unix,
                    label,
                    hwnd,
                } => {
                    cleanup::handle_cleanup_delete(cleanup::CleanupDeleteContext {
                        items,
                        open_paths,
                        permanent,
                        cutoff_unix,
                        label,
                        hwnd,
                        result_sender: &result_sender,
                        runtime: &copy_runtime,
                    });
                    // No Finished message — CleanupDeleteCompleted owns the lifecycle.
                    return CompletionBehavior::NoFinished;
                }
            }
            CompletionBehavior::SendFinished
        }));

        if let Some(report) = shelf_report {
            let finished_here = matches!(
                result,
                Ok(CompletionBehavior::SendFinished | CompletionBehavior::SendFinishedNoRefresh)
            );
            report.send(finished_here, copy_clean, &result_sender);
        }
        match result {
            Ok(CompletionBehavior::SendFinished) => {
                // Notify general completion for other operations.
                let _ = result_sender.send(FileOperationResult::Finished);
            }
            Ok(CompletionBehavior::SendFinishedNoRefresh) => {
                let _ = result_sender.send(FileOperationResult::FinishedNoRefresh);
            }
            Ok(CompletionBehavior::NoFinished) => {}
            Err(_) if is_cleanup_delete => {
                // The cleanup outcome guard already reported the run as
                // aborted; a generic failure + Finished would decrement the
                // in-progress counter a second time.
                log::error!("[FileOpWorker] cleanup run panicked");
                diag_error("file_operation_worker", "cleanup_worker_panic", &[]);
            }
            Err(e) => {
                let (msg, panic_payload) = if let Some(s) = e.downcast_ref::<&str>() {
                    (s.to_string(), "str")
                } else if let Some(s) = e.downcast_ref::<String>() {
                    (s.clone(), "string")
                } else {
                    ("unknown".to_string(), "unknown")
                };
                log::error!("[FileOpWorker] worker thread panicked");
                diag_error(
                    "file_operation_worker",
                    "worker_panic",
                    &[field_label("payload_kind", panic_payload)],
                );
                let failure = match organizer_operation {
                    Some((operation_id, rule_id, path, app_state_db)) => {
                        let recovered = match app_state_db
                            .reconcile_organizer_operation_completion(operation_id)
                        {
                            Ok(recovered) => recovered,
                            Err(error) => {
                                log::error!(
                                    "[ORGANIZER] Failed to recover operation {} panic: {}",
                                    operation_id,
                                    error
                                );
                                false
                            }
                        };
                        let already_terminal = recovered
                            || app_state_db
                                .get_organizer_operation(operation_id)
                                .ok()
                                .flatten()
                                .is_some_and(|operation| operation.status.is_terminal());
                        let terminal_after_panic = if already_terminal {
                            true
                        } else {
                            match app_state_db.finish_organizer_operation(
                                operation_id,
                                crate::domain::organizer_operation::OrganizerOperationStatus::Failed,
                                Some(&msg),
                            ) {
                                Ok(()) => false,
                                Err(crate::infrastructure::app_state_db::OrganizerOperationDbError::AlreadyFinalized(_)) => true,
                                Err(error) => {
                                    log::error!(
                                        "[ORGANIZER] Failed to persist operation {} panic: {}",
                                        operation_id,
                                        error
                                    );
                                    let _ = result_sender.send(FileOperationResult::OperationFailed {
                                        message: rust_i18n::t!(
                                            "organizer.issue_error",
                                            reason = error.to_string()
                                        )
                                        .to_string(),
                                    });
                                    false
                                }
                            }
                        };
                        if terminal_after_panic {
                            FileOperationResult::OrganizerOperationRecovered { operation_id }
                        } else {
                            FileOperationResult::OrganizerMoveFailed {
                                operation_id,
                                rule_id,
                                path,
                                message: msg,
                            }
                        }
                    }
                    None => match clipboard_paste_token {
                        Some(token) => FileOperationResult::ClipboardMoveFailed {
                            token,
                            message: msg,
                        },
                        None => FileOperationResult::OperationFailed { message: msg },
                    },
                };
                let _ = result_sender.send(failure);
                if !is_organizer_operation {
                    let _ = result_sender.send(FileOperationResult::Finished);
                }
            }
        }
    }
    // COM cleanup handled by _com (ComGuard) RAII Drop
}

#[cfg(test)]
mod tests {
    use super::{
        is_explicit_shell_namespace_path, sanitize_organizer_path, OrganizerInFlightRegistry,
    };
    use std::path::Path;

    #[test]
    fn shell_namespace_bypass_accepts_only_explicit_namespace_forms() {
        assert!(is_explicit_shell_namespace_path(Path::new(
            "shell:RecycleBinFolder"
        )));
        assert!(is_explicit_shell_namespace_path(Path::new(
            "::{645FF040-5081-101B-9F08-00AA002F954E}"
        )));
        assert!(is_explicit_shell_namespace_path(Path::new(
            r"\\?\::{645FF040-5081-101B-9F08-00AA002F954E}"
        )));

        assert!(!is_explicit_shell_namespace_path(Path::new(
            r"C:\Temp\file.txt"
        )));
        assert!(!is_explicit_shell_namespace_path(Path::new(
            r"C:\Temp\archive.zip\inside"
        )));
    }

    #[test]
    fn organizer_paths_reject_device_namespaces() {
        assert!(sanitize_organizer_path(Path::new(r"\\.\C:\Temp\file.txt")).is_err());
    }

    #[test]
    fn organizer_in_flight_guard_releases_path_on_drop() {
        let registry = OrganizerInFlightRegistry::default();
        let guard = registry
            .try_acquire("c:\\source\\report.txt".to_string())
            .expect("acquire path");

        assert!(registry.contains("c:\\source\\report.txt"));
        assert!(registry
            .try_acquire("c:\\source\\report.txt".to_string())
            .is_none());

        drop(guard);
        assert!(!registry.contains("c:\\source\\report.txt"));
    }

    #[test]
    fn organizer_in_flight_guard_acquires_multiple_paths_atomically() {
        let registry = OrganizerInFlightRegistry::default();
        let guard = registry
            .try_acquire_many([
                r"c:\source\report.txt".to_string(),
                r"c:\destination\report.txt".to_string(),
            ])
            .expect("acquire paths");

        assert!(registry.contains(r"c:\source\report.txt"));
        assert!(registry.contains(r"c:\destination\report.txt"));
        assert!(registry
            .try_acquire_many([
                r"c:\other\report.txt".to_string(),
                r"c:\destination\report.txt".to_string(),
            ])
            .is_none());
        assert!(!registry.contains(r"c:\other\report.txt"));

        drop(guard);
        assert!(!registry.contains(r"c:\source\report.txt"));
        assert!(!registry.contains(r"c:\destination\report.txt"));
    }

    #[test]
    fn organizer_path_rejects_a_symbolic_link() {
        let directory = tempfile::tempdir().expect("create temp directory");
        let target = directory.path().join("target.txt");
        let link = directory.path().join("link.txt");
        std::fs::write(&target, b"target").expect("create target");

        match std::os::windows::fs::symlink_file(&target, &link) {
            Ok(()) => assert!(sanitize_organizer_path(&link).is_err()),
            Err(error) if error.raw_os_error() == Some(1314) => {}
            Err(error) => panic!("unexpected symlink creation failure: {error}"),
        }
    }
}
