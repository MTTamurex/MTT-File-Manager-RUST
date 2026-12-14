//! Diagnostics for the details panel's folder size: how long it showed
//! "calculating" and what held its request back. Paths are kept in memory to
//! follow one wait; the log uses session-local numeric IDs.

use crate::infrastructure::diagnostic_logger::{
    self as diag, field_bool, field_duration_ms, field_label, field_u64,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn session_folder_id(session: u64, path: &Path) -> u64 {
    use std::hash::{BuildHasher, RandomState};
    use std::sync::LazyLock;
    // The process-local key never leaves memory. The session token prevents
    // linking the same folder across separate diagnostic captures.
    static KEY: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    KEY.hash_one((session, path))
}

pub(crate) fn folder_trace_id(path: &Path) -> u64 {
    diag::capture_session().map_or(0, |session| session_folder_id(session, path))
}

impl super::FolderSizeState {
    pub(crate) fn trace_invalidation(&self, path: &PathBuf, reason: &'static str) {
        if !diag::is_enabled() || self.awaits_revalidation(path) {
            return;
        }
        diag::diag_info(
            "folder_size_panel",
            "invalidated",
            &[
                field_u64("folder_id", folder_trace_id(path)),
                field_label("reason", reason),
                field_bool("panel_cached", self.panel_stale_cache.contains(path)),
                field_bool(
                    "summary_cached",
                    self.cache.peek(path).is_some_and(|s| s.has_counts()),
                ),
            ],
        );
    }
}

pub(super) fn log_revalidation(
    path: &Path,
    deadline: Instant,
    now: Instant,
    cached: bool,
    preview: bool,
) {
    let late = now.saturating_duration_since(deadline);
    diag::diag_info(
        "folder_size_panel",
        "revalidation_due",
        &[
            field_u64("folder_id", folder_trace_id(path)),
            field_duration_ms("planned", super::PANEL_STALE_REVALIDATION_DELAY),
            field_duration_ms("actual", super::PANEL_STALE_REVALIDATION_DELAY + late),
            field_duration_ms("late", late),
            field_bool("panel_cached", cached),
            field_bool("preview_requested", preview),
        ],
    );
}

/// Shorter waits are normal and not logged.
const MIN_LOGGED_WAIT: Duration = Duration::from_secs(1);

/// What the panel shows for a folder's size this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelSizeDisplay {
    Calculating,
    Shown,
    Unavailable,
    Suspended,
}

/// One finished wait, as logged.
#[derive(Debug, PartialEq, Eq)]
struct PanelWait {
    folder_id: u64,
    waited: Duration,
    requests: u64,
    discarded: u64,
    last_block: &'static str,
    outcome: &'static str,
}

impl PanelWait {
    fn log(&self) {
        diag::diag_info(
            "folder_size_panel",
            "wait_finished",
            &[
                field_u64("folder_id", self.folder_id),
                field_duration_ms("waited", self.waited),
                field_u64("requests", self.requests),
                field_u64("discarded_results", self.discarded),
                field_label("last_block", self.last_block),
                field_label("outcome", self.outcome),
            ],
        );
    }
}

struct Waiting {
    path: PathBuf,
    started: Instant,
    requests: u64,
    discarded: u64,
    last_block: &'static str,
}

#[derive(Default)]
pub struct PanelWaitTrace {
    waiting: Option<Waiting>,
    shown: Option<u64>,
    suspended: Option<u64>,
}

impl PanelWaitTrace {
    /// Called every frame the panel is drawn, with the folder whose size it
    /// shows (`None`: no folder, or the panel is hidden).
    pub fn observe(&mut self, path: Option<&Path>, display: PanelSizeDisplay, now: Instant) {
        let id =
            diag::capture_session().and_then(|session| path.map(|p| session_folder_id(session, p)));
        let suspended = id.filter(|_| display == PanelSizeDisplay::Suspended);
        if suspended != self.suspended {
            self.suspended = suspended;
            if let Some(id) = suspended {
                diag::diag_info(
                    "folder_size_panel",
                    "suspended_deletion",
                    &[field_u64("folder_id", id)],
                );
            }
        }
        let shown = id.filter(|_| display == PanelSizeDisplay::Shown);
        if shown != self.shown {
            self.shown = shown;
            if let Some(id) = shown {
                diag::diag_info(
                    "folder_size_panel",
                    "value_shown",
                    &[field_u64("folder_id", id)],
                );
            }
        }
        if let Some(wait) = self.update(path, display, now) {
            wait.log();
        }
    }

    /// A silent update can replace a visible result without a calculating frame.
    pub(crate) fn note_result(&mut self, path: &Path, request_id: u64, preview: bool) {
        if !diag::is_enabled() {
            return;
        }
        let id = folder_trace_id(path);
        if self.shown == Some(id) {
            self.shown = None;
        }
        diag::diag_info(
            "folder_size_panel",
            "result_accepted",
            &[
                field_u64("folder_id", id),
                field_u64("panel_request_id", request_id),
                field_bool("index_preview", preview),
            ],
        );
    }

    fn update(
        &mut self,
        path: Option<&Path>,
        display: PanelSizeDisplay,
        now: Instant,
    ) -> Option<PanelWait> {
        let same_folder = self
            .waiting
            .as_ref()
            .is_some_and(|waiting| path == Some(waiting.path.as_path()));
        if same_folder {
            return match display {
                PanelSizeDisplay::Calculating => None,
                PanelSizeDisplay::Shown => self.finish(now, "value_shown"),
                PanelSizeDisplay::Unavailable => self.finish(now, "unavailable"),
                PanelSizeDisplay::Suspended => self.finish(now, "suspended_deletion"),
            };
        }
        let finished = self.finish(now, "abandoned");
        if let (Some(path), PanelSizeDisplay::Calculating) = (path, display) {
            self.waiting = Some(Waiting {
                path: path.to_path_buf(),
                started: now,
                requests: 0,
                discarded: 0,
                last_block: "none",
            });
        }
        finished
    }

    fn finish(&mut self, now: Instant, outcome: &'static str) -> Option<PanelWait> {
        let waiting = self.waiting.take()?;
        let waited = now.saturating_duration_since(waiting.started);
        (waited >= MIN_LOGGED_WAIT).then_some(PanelWait {
            folder_id: folder_trace_id(&waiting.path),
            waited,
            requests: waiting.requests,
            discarded: waiting.discarded,
            last_block: waiting.last_block,
            outcome,
        })
    }

    fn waiting_on(&mut self, path: &Path) -> Option<&mut Waiting> {
        self.waiting
            .as_mut()
            .filter(|waiting| waiting.path.as_path() == path)
    }

    /// The panel sent a size request for `path`.
    pub fn note_request(&mut self, path: &Path) {
        if let Some(waiting) = self.waiting_on(path) {
            waiting.requests += 1;
        }
    }

    /// The panel's request for `path` was held back for `reason`.
    pub fn note_block(&mut self, path: &Path, reason: &'static str) {
        if let Some(waiting) = self.waiting_on(path) {
            waiting.last_block = reason;
        }
    }

    /// A size computed for `path` was dropped as older than a later change.
    pub fn note_discarded(&mut self, path: &Path) {
        if let Some(waiting) = self.waiting_on(path) {
            waiting.discarded += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLDER: &str = r"C:\Data\Folder";

    #[test]
    fn folder_correlation_is_shared_across_threads_but_scoped_to_one_session() {
        let folder = Path::new(FOLDER);
        let id = session_folder_id(1, folder);
        assert_eq!(
            id,
            std::thread::spawn(|| session_folder_id(1, Path::new(FOLDER)))
                .join()
                .unwrap()
        );
        assert_ne!(id, session_folder_id(1, Path::new("other")));
        assert_ne!(id, session_folder_id(2, folder));
    }

    #[test]
    fn a_long_wait_records_requests_blocks_and_how_it_ended() {
        let mut trace = PanelWaitTrace::default();
        let folder = Path::new(FOLDER);
        let start = Instant::now();
        let calculating = PanelSizeDisplay::Calculating;
        assert_eq!(trace.update(Some(folder), calculating, start), None);
        trace.note_block(folder, "awaits_revalidation");
        trace.note_request(folder);
        trace.note_discarded(folder);
        trace.note_request(Path::new(r"C:\Data\Other"));
        assert_eq!(trace.update(Some(folder), calculating, start), None);

        let end = start + Duration::from_secs(3);
        assert_eq!(
            trace.update(Some(folder), PanelSizeDisplay::Shown, end),
            Some(PanelWait {
                folder_id: folder_trace_id(folder),
                waited: Duration::from_secs(3),
                requests: 1,
                discarded: 1,
                last_block: "awaits_revalidation",
                outcome: "value_shown",
            })
        );
        assert_eq!(
            trace.update(Some(folder), PanelSizeDisplay::Shown, end),
            None
        );
    }

    #[test]
    fn deletion_ends_the_wait_and_suspended_time_is_never_counted() {
        let mut trace = PanelWaitTrace::default();
        let path = Some(Path::new(FOLDER));
        let start = Instant::now();
        trace.update(path, PanelSizeDisplay::Calculating, start);
        let pause = start + Duration::from_secs(2);
        let wait = trace
            .update(path, PanelSizeDisplay::Suspended, pause)
            .unwrap();
        assert_eq!(wait.outcome, "suspended_deletion");
        assert_eq!(wait.waited, Duration::from_secs(2));
        let resume = pause + Duration::from_secs(30);
        assert!(trace
            .update(path, PanelSizeDisplay::Suspended, resume)
            .is_none());
        assert!(trace
            .update(path, PanelSizeDisplay::Calculating, resume)
            .is_none());
        assert!(trace
            .update(
                path,
                PanelSizeDisplay::Shown,
                resume + Duration::from_millis(50)
            )
            .is_none());
    }

    #[test]
    fn short_waits_are_not_logged() {
        let mut trace = PanelWaitTrace::default();
        let folder = Path::new(FOLDER);
        let start = Instant::now();
        trace.update(Some(folder), PanelSizeDisplay::Calculating, start);
        let end = start + MIN_LOGGED_WAIT - Duration::from_millis(1);
        assert_eq!(
            trace.update(Some(folder), PanelSizeDisplay::Shown, end),
            None
        );
    }

    #[test]
    fn leaving_the_folder_ends_its_wait_and_may_start_another() {
        let mut trace = PanelWaitTrace::default();
        let folder = Path::new(FOLDER);
        let other = Path::new(r"C:\Data\Other");
        let start = Instant::now();
        trace.update(Some(folder), PanelSizeDisplay::Calculating, start);
        let later = start + Duration::from_secs(2);
        let finished = trace
            .update(Some(other), PanelSizeDisplay::Calculating, later)
            .unwrap();
        assert_eq!(finished.outcome, "abandoned");
        assert_eq!(finished.last_block, "none");

        let end = later + Duration::from_secs(1);
        let finished = trace
            .update(Some(other), PanelSizeDisplay::Unavailable, end)
            .unwrap();
        assert_eq!(finished.outcome, "unavailable");
        assert_eq!(finished.waited, Duration::from_secs(1));
        assert_eq!(trace.update(None, PanelSizeDisplay::Shown, end), None);
    }
}
