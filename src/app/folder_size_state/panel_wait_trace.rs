//! Diagnostics for the details panel's folder size: how long it showed
//! "calculating" and what held its request back. Paths are kept in memory to
//! follow one wait; only durations, counts and fixed labels are logged.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Shorter waits are normal and not logged.
const MIN_LOGGED_WAIT: Duration = Duration::from_secs(1);

/// What the panel shows for a folder's size this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelSizeDisplay {
    Calculating,
    Shown,
    Unavailable,
}

/// One finished wait, as logged.
#[derive(Debug, PartialEq, Eq)]
struct PanelWait {
    waited: Duration,
    requests: u64,
    discarded: u64,
    last_block: &'static str,
    outcome: &'static str,
}

impl PanelWait {
    fn log(&self) {
        use crate::infrastructure::diagnostic_logger::{
            diag_info, field_duration_ms, field_label, field_u64,
        };
        diag_info(
            "folder_size_panel",
            "wait_finished",
            &[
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
}

impl PanelWaitTrace {
    /// Called every frame the panel is drawn, with the folder whose size it
    /// shows (`None`: no folder, or the panel is hidden).
    pub fn observe(&mut self, path: Option<&Path>, display: PanelSizeDisplay, now: Instant) {
        if let Some(wait) = self.update(path, display, now) {
            wait.log();
        }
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
