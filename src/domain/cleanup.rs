//! Cleanup feature domain types
//!
//! Pure data types for the file/folder cleanup feature. The scanner is
//! read-only; deletion goes through the shell operation worker. Safety rules:
//! only built-in category roots are scanned, reparse points are never
//! traversed or deleted, and the reviewed items are revalidated before
//! deletion even when there is no minimum age.

use crate::domain::undo::FileIdentity;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};

/// Built-in cleanup categories. Each variant maps to curated locations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CleanupCategoryId {
    UserTemp,
    SystemTemp,
    DirectXShaderCache,
    ErrorReports,
    CrashDumps,
    ExplorerThumbnailCache,
    DevelopmentCaches,
    GpuShaderCache,
    UserErrorReports,
    WindowsMinidumps,
}

impl CleanupCategoryId {
    /// Fixed display order for the review UI.
    pub const ALL: [Self; 10] = [
        Self::UserTemp,
        Self::SystemTemp,
        Self::DirectXShaderCache,
        Self::ErrorReports,
        Self::CrashDumps,
        Self::ExplorerThumbnailCache,
        Self::DevelopmentCaches,
        Self::GpuShaderCache,
        Self::UserErrorReports,
        Self::WindowsMinidumps,
    ];

    /// Expanding the catalog must not silently expand the default deletion.
    pub fn selected_by_default(self) -> bool {
        matches!(
            self,
            Self::UserTemp
                | Self::SystemTemp
                | Self::DirectXShaderCache
                | Self::ErrorReports
                | Self::CrashDumps
                | Self::ExplorerThumbnailCache
        )
    }
}

/// A built-in cleanup category and the roots it may scan (first-level entries only).
#[derive(Clone, Debug)]
pub struct CleanupCategory {
    pub id: CleanupCategoryId,
    pub roots: Vec<PathBuf>,
}

impl CleanupCategory {
    /// Only direct children are reviewable. A root itself or a path deeper
    /// than its first level must never become a separate deletion candidate.
    pub fn contains_path(&self, path: &std::path::Path) -> bool {
        path.file_name().is_some()
            && path
                .parent()
                .is_some_and(|parent| self.roots.iter().any(|root| parent == root))
    }
}

/// One deletable first-level entry found by the scan.
#[derive(Clone, Debug, serde::Serialize)]
pub struct CleanupCandidate {
    pub path: PathBuf,
    pub category_id: CleanupCategoryId,
    /// File size or total size of a fully measured folder.
    pub size: u64,
    pub is_dir: bool,
    /// The displayed item's own modification time, in Unix seconds.
    /// The age filter also considers creation and all descendants.
    pub modified_unix: u64,
    /// A different folder can contain another link to the same file under
    /// the same name, with identical metadata. Keep the reviewed parent too.
    #[serde(skip)]
    pub(crate) root_identity: FileIdentity,
    /// In-memory comparison of the reviewed metadata, including descendants.
    /// The display time alone loses subsecond changes.
    #[serde(skip)]
    pub(crate) metadata_stamp: u64,
}

#[cfg(test)]
pub(crate) fn test_candidate(
    path: impl Into<PathBuf>,
    category_id: CleanupCategoryId,
    size: u64,
) -> CleanupCandidate {
    CleanupCandidate {
        path: path.into(),
        category_id,
        size,
        is_dir: false,
        modified_unix: 0,
        root_identity: FileIdentity {
            volume_serial: 0,
            file_index: 0,
        },
        metadata_stamp: 0,
    }
}

impl CleanupCandidate {
    pub(crate) fn file_name(&self) -> std::borrow::Cow<'_, str> {
        self.path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy()
    }
}

/// Mutable scan progress shared with the UI thread via `Arc<Mutex<..>>`.
#[derive(Clone, Copy, Debug, Default)]
pub struct CleanupScanProgress {
    /// Index in this drive's category list. None while checking the roots.
    pub category_index: Option<usize>,
    /// All entries visited, including descendants and items rejected by filters.
    pub examined: u64,
    /// Examined count at the start of this category.
    pub category_start: u64,
    /// Files and folders in the index, before pruning by age or safety rules.
    pub category_indexed: Option<u64>,
    /// Only the top-level items that can actually be reviewed.
    pub entries_seen: u64,
    pub bytes_found: u64,
}

pub type SharedCleanupScanProgress = std::sync::Arc<std::sync::Mutex<CleanupScanProgress>>;

/// Lifecycle of the cleanup modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CleanupPhase {
    Idle,
    Scanning,
    Review,
    Failed(String),
}

/// Permanent deletion is the default. The user can opt into the Recycle Bin
/// during review; this leaves the space occupied until the bin is emptied.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CleanupDeleteMode {
    RecycleBin,
    Permanent,
}

impl CleanupDeleteMode {
    pub fn preference_value(self) -> &'static str {
        match self {
            CleanupDeleteMode::RecycleBin => "recycle_bin",
            CleanupDeleteMode::Permanent => "permanent",
        }
    }

    pub fn from_preference_value(value: &str) -> Option<Self> {
        match value {
            "recycle_bin" => Some(CleanupDeleteMode::RecycleBin),
            "permanent" => Some(CleanupDeleteMode::Permanent),
            _ => None,
        }
    }
}

/// Details retained by one operations panel entry. A locked child can prevent
/// removing the whole reviewed folder. Only the reviewed path and reason go
/// into the local history.
pub struct CleanupSkip {
    pub path: PathBuf,
    pub reason: String,
    pub(crate) locked_child: Option<PathBuf>,
    pub(crate) file_users: Option<Arc<CleanupFileUsers>>,
}

/// Captured at the sharing violation. Only the operations panel retains the
/// query; the background queue keeps a weak reference to it.
pub(crate) struct CleanupFileUsers {
    pub identity: FileIdentity,
    pub detected_at_filetime: u64,
    pub scheduled: AtomicBool,
    pub programs: OnceLock<Option<String>>,
}

impl CleanupFileUsers {
    pub(crate) fn new(identity: FileIdentity, detected_at_filetime: u64) -> Self {
        Self {
            identity,
            detected_at_filetime,
            scheduled: AtomicBool::new(false),
            programs: OnceLock::new(),
        }
    }
}

impl CleanupSkip {
    pub(crate) fn new(path: PathBuf, reason: impl Into<String>) -> Self {
        Self {
            path,
            reason: reason.into(),
            locked_child: None,
            file_users: None,
        }
    }

    pub(crate) fn locked_path(&self) -> &Path {
        self.locked_child.as_deref().unwrap_or(&self.path)
    }
}

/// Persisted history entry for a cleanup run.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CleanupRunSummary {
    pub deleted_count: usize,
    pub deleted_bytes: u64,
    /// (path, reason) for items that were not deleted.
    pub skipped: Vec<(String, String)>,
    pub aborted: bool,
    pub permanent: bool,
    /// Unix seconds when the run finished.
    pub finished_at_unix: u64,
}

/// Runs kept in the persisted history.
const CLEANUP_HISTORY_CAP: usize = 20;
/// Skipped entries kept per persisted run (a run can skip thousands of
/// locked temp files; the preference store must stay small).
pub(crate) const CLEANUP_HISTORY_SKIPPED_CAP: usize = 50;

impl CleanupRunSummary {
    /// Appends a run to the history ring (most recent last), keeping at most
    /// `CLEANUP_HISTORY_CAP` runs and `CLEANUP_HISTORY_SKIPPED_CAP` skipped
    /// entries per run.
    pub fn push_history(history: &mut Vec<CleanupRunSummary>, summary: &CleanupRunSummary) {
        let mut entry = summary.clone();
        entry.skipped.truncate(CLEANUP_HISTORY_SKIPPED_CAP);
        history.push(entry);
        let excess = history.len().saturating_sub(CLEANUP_HISTORY_CAP);
        history.drain(..excess);
    }

    /// Serializes the history ring (most recent last) to the compact JSON
    /// stored in the `cleanup_history` preference (paths are kept as strings —
    /// this is a local audit trail).
    pub fn encode_history(history: &[CleanupRunSummary]) -> String {
        let start = history.len().saturating_sub(CLEANUP_HISTORY_CAP);
        serde_json::to_string(&&history[start..]).unwrap_or_else(|_| "[]".to_string())
    }

    pub fn decode_history(json: &str) -> Vec<CleanupRunSummary> {
        serde_json::from_str::<Vec<CleanupRunSummary>>(json).unwrap_or_default()
    }

    /// Reviewed bytes removed before a permanent deletion stopped mid-folder.
    pub fn partial_bytes_from(
        partial_remaining: &[(PathBuf, u64)],
        sizes: &HashMap<PathBuf, u64>,
    ) -> u64 {
        partial_remaining
            .iter()
            .map(|(path, remaining)| {
                sizes
                    .get(path)
                    .copied()
                    .unwrap_or(0)
                    .saturating_sub(*remaining)
            })
            .sum()
    }

    /// Sums deleted bytes of the candidates the run accepted, using the scan
    /// sizes recorded before deletion.
    pub fn deleted_bytes_from(deleted: &[PathBuf], sizes: &HashMap<PathBuf, u64>) -> u64 {
        deleted
            .iter()
            .map(|path| sizes.get(path).copied().unwrap_or(0))
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_mode_round_trips_preference_value() {
        assert_eq!(
            CleanupDeleteMode::from_preference_value(
                CleanupDeleteMode::RecycleBin.preference_value()
            ),
            Some(CleanupDeleteMode::RecycleBin)
        );
        assert_eq!(
            CleanupDeleteMode::from_preference_value(
                CleanupDeleteMode::Permanent.preference_value()
            ),
            Some(CleanupDeleteMode::Permanent)
        );
        assert_eq!(CleanupDeleteMode::from_preference_value("bogus"), None);
    }

    #[test]
    fn history_round_trips_and_caps_entries() {
        let history: Vec<CleanupRunSummary> = (0..30)
            .map(|i| CleanupRunSummary {
                deleted_count: i,
                deleted_bytes: 0,
                skipped: vec![("file.txt".to_string(), "locked".to_string())],
                aborted: false,
                permanent: false,
                finished_at_unix: i as u64,
            })
            .collect();
        let encoded = CleanupRunSummary::encode_history(&history);
        let decoded = CleanupRunSummary::decode_history(&encoded);
        assert_eq!(decoded.len(), 20);
        assert_eq!(decoded.last().unwrap().deleted_count, 29);
    }

    #[test]
    fn push_history_caps_runs_and_skipped_entries() {
        let mut history = Vec::new();
        let summary = CleanupRunSummary {
            deleted_count: 0,
            deleted_bytes: 0,
            skipped: (0..500)
                .map(|i| (format!("file{i}.tmp"), "locked".to_string()))
                .collect(),
            aborted: false,
            permanent: true,
            finished_at_unix: 0,
        };
        for _ in 0..25 {
            CleanupRunSummary::push_history(&mut history, &summary);
        }
        assert_eq!(history.len(), CLEANUP_HISTORY_CAP);
        assert!(history
            .iter()
            .all(|run| run.skipped.len() == CLEANUP_HISTORY_SKIPPED_CAP));
    }

    #[test]
    fn partial_bytes_credit_only_what_was_removed() {
        let mut sizes = HashMap::new();
        sizes.insert(PathBuf::from("a"), 100_u64);
        sizes.insert(PathBuf::from("b"), 5_u64);
        let partial = vec![
            (PathBuf::from("a"), 30_u64),
            (PathBuf::from("b"), 9_u64),
            (PathBuf::from("unknown"), 1_u64),
        ];
        assert_eq!(CleanupRunSummary::partial_bytes_from(&partial, &sizes), 70);
    }

    #[test]
    fn history_decode_tolerates_garbage() {
        assert!(CleanupRunSummary::decode_history("not json").is_empty());
    }

    #[test]
    fn deleted_bytes_sums_known_sizes_only() {
        let mut sizes = HashMap::new();
        sizes.insert(PathBuf::from("a"), 10_u64);
        sizes.insert(PathBuf::from("b"), 5_u64);
        let deleted = vec![PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("c")];
        assert_eq!(CleanupRunSummary::deleted_bytes_from(&deleted, &sizes), 15);
    }
}
