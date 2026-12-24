//! Cleanup feature state
//!
//! Owns the lifecycle of a cleanup run (scan → review → delete → summary)
//! plus the persisted run history. Channels follow the app convention: the
//! scan worker sends `CleanupScanMessage`s on a std mpsc channel drained once
//! per frame; delete progress arrives through the shared file-operation
//! result channel.

use crate::app::cleanup_selection::CleanupSelection;
use crate::domain::cleanup::{
    CleanupCandidate, CleanupCategoryId, CleanupDeleteMode, CleanupPhase, CleanupRunSummary,
};
use crate::infrastructure::copy_engine::OperationText;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc::Receiver, Arc};
use std::time::Instant;

/// Default age filter: only entries untouched for at least a week (the same
/// threshold Windows uses for temporary files). Running programs can keep
/// unlocked temp files for hours or days.
pub const DEFAULT_CLEANUP_AGE_HOURS: u64 = 168;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupAge {
    Any,
    Day,
    Week,
}

impl CleanupAge {
    pub const ALL: [Self; 3] = [Self::Any, Self::Day, Self::Week];

    fn hours(self) -> Option<u64> {
        match self {
            Self::Any => None,
            Self::Day => Some(24),
            Self::Week => Some(168),
        }
    }
}

/// Persisted age filter, falling back to the default when the stored value
/// is not one of the offered choices.
pub fn age_hours_from_preference(value: Option<&str>) -> u64 {
    value
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|&hours| CleanupAge::ALL.iter().any(|age| age.hours() == Some(hours)))
        .unwrap_or(DEFAULT_CLEANUP_AGE_HOURS)
}

pub struct CleanupState {
    pub phase: CleanupPhase,
    /// Receiver of the active scan job; `None` when idle.
    pub scan_receiver: Option<Receiver<crate::infrastructure::cleanup_scan::CleanupScanMessage>>,
    /// Incremented every time a new scan starts; results carrying an older
    /// generation are discarded.
    scan_generation: Arc<AtomicU64>,
    pub scan_progress: crate::domain::cleanup::SharedCleanupScanProgress,
    pub(crate) scan_started: Instant,
    /// Cancels the running scan.
    pub scan_cancel: Arc<AtomicBool>,
    /// A confirmed run is executing in the operations panel.
    pub delete_running: bool,
    /// Scanned candidates and what the user selected for deletion.
    pub selection: CleanupSelection,
    /// The scan stopped early in at least one category (candidate cap).
    pub scan_truncated: bool,
    pub delete_mode: CleanupDeleteMode,
    /// The last bounded choice. Saving other preferences during a review
    /// must never make the temporary "Any age" choice permanent.
    pub(crate) preferred_age_hours: u64,
    any_age: bool,
    /// Drive root whose category roots are scanned (e.g. `C:\`).
    pub drive_root: Option<PathBuf>,
    /// Age cutoff (unix seconds) captured when the scan started; reused by
    /// the delete worker so revalidation matches what the user reviewed.
    pub scan_cutoff_unix: Option<u64>,
    /// Categories included in this drive's scan, even those with no candidates.
    pub review_categories: Vec<CleanupCategoryId>,
    /// Drives only the file pane, independently of the deletion selection.
    pub active_category: Option<CleanupCategoryId>,
    /// Summary shown by the details view (phase `Completed`).
    pub summary: Option<CleanupRunSummary>,
    /// Result of the last finished run, opened from its notification.
    pub last_summary: Option<CleanupRunSummary>,
    /// Most recent runs (oldest first), capped by `CleanupRunSummary::encode_history`.
    pub history: Vec<CleanupRunSummary>,
}

impl CleanupState {
    pub fn new() -> Self {
        Self {
            phase: CleanupPhase::Idle,
            scan_receiver: None,
            scan_generation: Arc::new(AtomicU64::new(0)),
            scan_progress: Arc::new(std::sync::Mutex::new(
                crate::domain::cleanup::CleanupScanProgress::default(),
            )),
            scan_started: Instant::now(),
            scan_cancel: Arc::new(AtomicBool::new(false)),
            delete_running: false,
            selection: CleanupSelection::default(),
            scan_truncated: false,
            delete_mode: CleanupDeleteMode::Permanent,
            preferred_age_hours: DEFAULT_CLEANUP_AGE_HOURS,
            any_age: false,
            drive_root: None,
            scan_cutoff_unix: None,
            review_categories: Vec::new(),
            active_category: None,
            summary: None,
            last_summary: None,
            history: Vec::new(),
        }
    }

    /// Startup constructor applying persisted preferences.
    pub fn with_persisted(
        age_hours: u64,
        delete_mode: CleanupDeleteMode,
        history: Vec<CleanupRunSummary>,
    ) -> Self {
        Self {
            preferred_age_hours: age_hours,
            delete_mode,
            history,
            ..Self::new()
        }
    }

    pub fn age_filter(&self) -> CleanupAge {
        if self.any_age {
            CleanupAge::Any
        } else if self.preferred_age_hours == 24 {
            CleanupAge::Day
        } else {
            CleanupAge::Week
        }
    }

    pub fn set_age_filter(&mut self, age: CleanupAge) {
        self.any_age = age == CleanupAge::Any;
        if let Some(hours) = age.hours() {
            self.preferred_age_hours = hours;
        }
    }

    /// Reserves a fresh scan generation and returns it.
    pub fn next_scan_generation(&self) -> u64 {
        self.scan_generation.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn current_scan_generation(&self) -> u64 {
        self.scan_generation.load(Ordering::Relaxed)
    }

    /// True while the modal is shown in any phase (blocks panel input).
    pub fn is_open(&self) -> bool {
        self.phase != CleanupPhase::Idle
    }

    /// True while a scan or review is open (prevents starting another).
    pub fn is_active(&self) -> bool {
        matches!(self.phase, CleanupPhase::Scanning | CleanupPhase::Review)
    }

    /// True while the scan worker is producing progress (drives background
    /// repaints; the other phases are static and repaint on input only).
    pub fn is_working(&self) -> bool {
        self.phase == CleanupPhase::Scanning
    }

    /// Operations panel title in the current language.
    pub fn title(&self) -> String {
        self.operation_label().localized(&rust_i18n::locale())
    }

    /// Retained results can outlive the language selected when the run started.
    pub(crate) fn operation_label(&self) -> OperationText {
        match self.drive_root.as_deref() {
            Some(root) => OperationText::CleanupDrive(
                root.to_string_lossy()
                    .trim_end_matches(['\\', '/'])
                    .to_owned(),
            ),
            None => OperationText::Key("cleanup.title"),
        }
    }

    /// Resets per-run data before a new scan. Cancels any still-running
    /// previous scan first so stale workers stop spinning.
    pub fn begin_scan(&mut self, now_unix: u64) {
        self.scan_cancel.store(true, Ordering::Relaxed);
        self.scan_started = Instant::now();
        self.scan_cutoff_unix = self
            .age_filter()
            .hours()
            .map(|hours| now_unix.saturating_sub(hours * 3600));
        self.scan_receiver = None;
        self.phase = CleanupPhase::Scanning;
        self.selection = CleanupSelection::default();
        self.scan_truncated = false;
        self.summary = None;
        self.review_categories.clear();
        self.active_category = None;
        self.scan_cancel = Arc::new(AtomicBool::new(false));
        // Fresh counters: the scan adds to them, and a cancelled previous
        // scan thread may still write to the old ones.
        self.scan_progress = Arc::new(std::sync::Mutex::new(
            crate::domain::cleanup::CleanupScanProgress::default(),
        ));
    }

    /// Accepts a generation-checked scan and applies the category defaults.
    pub fn accept_scan_result(&mut self, candidates: Vec<CleanupCandidate>, truncated: bool) {
        self.scan_truncated = truncated;
        self.selection = CleanupSelection::new(candidates);
        self.active_category = self
            .selection
            .groups()
            .first()
            .map(|group| group.category)
            .or_else(|| self.review_categories.first().copied());
        self.phase = CleanupPhase::Review;
        self.scan_receiver = None;
    }

    /// Clears all per-run state (used on close/cancel/failed).
    pub fn reset(&mut self) {
        self.phase = CleanupPhase::Idle;
        self.any_age = false;
        self.scan_cutoff_unix = None;
        self.scan_receiver = None;
        self.selection = CleanupSelection::default();
        self.scan_truncated = false;
        self.summary = None;
        self.review_categories.clear();
        self.active_category = None;
        self.drive_root = None;
    }
}

impl Default for CleanupState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::cleanup::test_candidate as candidate;

    #[test]
    fn retained_cleanup_label_keeps_the_drive_and_follows_the_display_language() {
        let mut state = CleanupState::new();
        state.drive_root = Some(r"C:\".into());
        let label = state.operation_label();
        assert_eq!(state.title(), label.localized(&rust_i18n::locale()));
        state.reset();
        assert_eq!(state.title(), rust_i18n::t!("cleanup.title"));
        for locale in ["en", "pt-BR", "ru", "el", "zh-CN"] {
            assert_eq!(
                label.localized(locale),
                rust_i18n::t!("cleanup.title_drive", locale = locale, drive = "C:")
            );
        }
    }

    #[test]
    fn accept_scan_result_selects_user_temp_and_moves_to_review() {
        let mut state = CleanupState::new();
        state.accept_scan_result(vec![candidate("a", CleanupCategoryId::UserTemp, 7)], false);
        assert_eq!(state.phase, CleanupPhase::Review);
        assert_eq!(state.selection.selected_count(), 1);
        assert_eq!(state.selection.selected_bytes(), 7);
        assert!(state.scan_receiver.is_none());
    }

    #[test]
    fn reset_clears_run_state() {
        let mut state = CleanupState::new();
        state.accept_scan_result(vec![candidate("a", CleanupCategoryId::UserTemp, 1)], false);
        state.reset();
        assert_eq!(state.phase, CleanupPhase::Idle);
        assert!(state.selection.is_empty());
        assert_eq!(state.selection.selected_count(), 0);
    }

    #[test]
    fn age_preference_accepts_only_offered_choices() {
        assert_eq!(age_hours_from_preference(Some("24")), 24);
        assert_eq!(age_hours_from_preference(Some("168")), 168);
        assert_eq!(
            age_hours_from_preference(Some("0")),
            DEFAULT_CLEANUP_AGE_HOURS
        );
        assert_eq!(
            age_hours_from_preference(Some("1")),
            DEFAULT_CLEANUP_AGE_HOURS
        );
        assert_eq!(
            age_hours_from_preference(Some("bogus")),
            DEFAULT_CLEANUP_AGE_HOURS
        );
        assert_eq!(age_hours_from_preference(None), DEFAULT_CLEANUP_AGE_HOURS);
    }

    #[test]
    fn any_age_is_only_for_this_cleanup_and_never_overwrites_the_preference() {
        let now = 1_000_000;
        for (hours, age) in [(24, CleanupAge::Day), (168, CleanupAge::Week)] {
            let mut state =
                CleanupState::with_persisted(hours, CleanupDeleteMode::Permanent, vec![]);
            state.begin_scan(now);
            assert_eq!(state.scan_cutoff_unix, Some(now - hours * 3600));
            state.set_age_filter(CleanupAge::Any);
            state.begin_scan(now);
            assert_eq!(state.scan_cutoff_unix, None);
            assert_eq!(state.age_filter(), CleanupAge::Any);
            assert_eq!(state.preferred_age_hours, hours);
            state.reset();
            assert_eq!(state.age_filter(), age);
        }
    }

    #[test]
    fn switching_back_to_a_bounded_age_updates_the_preference() {
        let mut state = CleanupState::new();
        assert_eq!(state.age_filter(), CleanupAge::Week);
        state.set_age_filter(CleanupAge::Any);
        state.set_age_filter(CleanupAge::Day);
        state.set_age_filter(CleanupAge::Any);
        state.reset();
        assert_eq!(state.age_filter(), CleanupAge::Day);
        assert_eq!(state.preferred_age_hours, 24);
    }

    #[test]
    fn begin_scan_starts_with_fresh_progress() {
        let mut state = CleanupState::new();
        if let Ok(mut progress) = state.scan_progress.lock() {
            progress.category_index = Some(3);
            progress.category_start = 200;
            progress.category_indexed = Some(1500);
            progress.examined = 900;
            progress.entries_seen = 300;
            progress.bytes_found = 2_000;
        }
        let previous = Arc::clone(&state.scan_progress);
        state.scan_started -= std::time::Duration::from_secs(60);
        let before = Instant::now();
        state.begin_scan(0);
        let progress = state.scan_progress.lock().expect("progress");
        assert!(state.scan_started >= before);
        assert_eq!(
            (progress.category_index, progress.category_indexed),
            (None, None)
        );
        assert_eq!((progress.examined, progress.category_start), (0, 0));
        assert_eq!((progress.entries_seen, progress.bytes_found), (0, 0));
        assert!(!Arc::ptr_eq(&previous, &state.scan_progress));
    }

    #[test]
    fn default_delete_mode_is_permanent() {
        assert_eq!(
            CleanupState::new().delete_mode,
            CleanupDeleteMode::Permanent
        );
    }

    #[test]
    fn scan_generation_increments() {
        let state = CleanupState::new();
        assert_eq!(state.next_scan_generation(), 1);
        assert_eq!(state.next_scan_generation(), 2);
        assert_eq!(state.current_scan_generation(), 2);
    }
}
