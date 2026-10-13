//! Cleanup feature domain types
//!
//! Pure data types for the file/folder cleanup feature. The scanner is
//! read-only; deletion goes through the shell operation worker. Safety rules:
//! only built-in category roots are scanned, reparse points are never
//! traversed or deleted, and an age filter is applied at scan time and
//! re-validated at delete time.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// Built-in cleanup categories. Each variant maps to curated, rebuildable
/// junk locations. Never extend this with arbitrary user input in v1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CleanupCategoryId {
    UserTemp,
    SystemTemp,
    DirectXShaderCache,
    ErrorReports,
    CrashDumps,
    ExplorerThumbnailCache,
}

impl CleanupCategoryId {
    /// Fixed display order for the review UI.
    pub const ALL: [CleanupCategoryId; 6] = [
        CleanupCategoryId::UserTemp,
        CleanupCategoryId::SystemTemp,
        CleanupCategoryId::DirectXShaderCache,
        CleanupCategoryId::ErrorReports,
        CleanupCategoryId::CrashDumps,
        CleanupCategoryId::ExplorerThumbnailCache,
    ];
}

/// A built-in cleanup category: the roots it may scan (first-level entries
/// only) and, optionally, file-name patterns restricted to the root itself.
#[derive(Clone, Debug)]
pub struct CleanupCategory {
    pub id: CleanupCategoryId,
    pub roots: Vec<PathBuf>,
    /// When set, only first-level files whose lower-cased name starts with
    /// one of these prefixes are candidates; directories are skipped.
    pub file_patterns: Option<Vec<&'static str>>,
}

impl CleanupCategory {
    /// True when `path` is lexically inside one of this category's roots
    /// (after normalization performed by the scanner). This is the final
    /// containment guard before a candidate is accepted.
    pub fn contains_path(&self, path: &std::path::Path) -> bool {
        self.roots.iter().any(|root| path.starts_with(root))
    }
}

/// One deletable first-level entry found by the scan.
#[derive(Clone, Debug, serde::Serialize)]
pub struct CleanupCandidate {
    pub path: PathBuf,
    pub category_id: CleanupCategoryId,
    /// Total bytes of the entry (file size, or recursive folder size when
    /// computable; 0 when the folder could not be fully measured).
    pub size: u64,
    pub is_dir: bool,
    /// Last activity (newest of modified and created) as unix seconds. For
    /// folders this includes everything inside.
    pub modified_unix: u64,
}

/// Mutable scan progress shared with the UI thread via `Arc<Mutex<..>>`.
#[derive(Clone, Debug, Default)]
pub struct CleanupScanProgress {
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
    /// Details of the last finished run (opened from its notification); the
    /// run itself executes in the operations panel.
    Completed,
    Failed(String),
}

/// Deletion mode for a cleanup run. Permanent is the default (cleanup targets
/// are rebuildable caches, and recycling them frees no space); the Recycle
/// Bin is an opt-in toggle in the review step.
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

/// Final result of a cleanup run, also used for the persisted history entry.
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
const CLEANUP_HISTORY_SKIPPED_CAP: usize = 50;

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

    /// Bytes freed by folders the shell removed only partly: scan size minus
    /// what is still inside.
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
