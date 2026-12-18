//! Folder sizes from the search service: which errors are worth asking again
//! for, and for how long.
//!
//! A folder the service cannot answer for right now (busy, preparing the
//! client's access scope, catching up with the journal) is retried briefly and
//! then handed back to the UI, which parks it and asks again once its volume
//! answers. The workers are serial: one folder must never hold the others
//! back for a whole busy period.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use crate::infrastructure::global_search::FolderSizeClient;

/// Keep the worker's pipe only while more work is arriving. After a short
/// idle interval release both ends and return to the normal blocking receive.
pub(super) fn next_job<T>(
    client: &FolderSizeClient,
    input: &std::sync::mpsc::Receiver<T>,
) -> Option<T> {
    if let Some(wait) = client.idle_time_left() {
        if let Ok(job) = input.recv_timeout(wait) {
            return Some(job);
        }
        client.disconnect();
    }
    input.recv().ok()
}

/// How long one folder keeps asking while the service cannot answer it.
pub(super) const RETRY_BUDGET: Duration = Duration::from_secs(2);
const INITIAL_RETRY_DELAY: Duration = Duration::from_millis(50);
const MAX_RETRY_DELAY: Duration = Duration::from_millis(500);
/// Spacing between busy retries. The service answers only two rejections at a
/// time and drops further connections without a reply, so do not hammer it.
const BUSY_MIN_RETRY_DELAY: Duration = Duration::from_millis(250);
/// After the service could not answer for a volume, how long its other
/// folders fail without asking before one folder asks again, once.
const VOLUME_PAUSE: Duration = Duration::from_secs(1);

/// Error of a folder skipped while its volume is paused.
pub(super) const VOLUME_PAUSED: &str = "Folder size service paused for this volume";

type Sizes = (u64, u64, u64);

/// What a folder-size error says. Service errors are fixed texts; transport
/// errors come from the pipe client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ErrorKind {
    Busy,
    ScopePreparing,
    RefreshPending,
    SizesNotLoaded,
    SizesUnavailable,
    VolumeNotReady,
    VolumeNotIndexed,
    VolumePaused,
    ServiceUnavailable,
    Transport,
    Timeout,
    LiveValidation,
    IdentityChanged,
    AccessDenied,
    NotFound,
    Cancelled,
    Other,
}

const TRANSPORT_ERRORS: [&str; 7] = [
    "all pipe instances are busy",
    "no process is on the other end of the pipe",
    "pipe closed during read",
    "pipe closed during write",
    "peeknamedpipe failed",
    "readfile failed",
    "writefile failed",
];

impl ErrorKind {
    pub(super) fn of(message: &str) -> Self {
        if message == mtt_search_protocol::ACCESS_SCOPE_PREPARING {
            return Self::ScopePreparing;
        }
        match message {
            "cancelled" => return Self::Cancelled,
            VOLUME_PAUSED => return Self::VolumePaused,
            "Index refresh pending" => return Self::RefreshPending,
            "Sizes not loaded" => return Self::SizesNotLoaded,
            "Sizes unavailable" => return Self::SizesUnavailable,
            "Volume not ready" => return Self::VolumeNotReady,
            "Volume not indexed" => return Self::VolumeNotIndexed,
            "Live path validation failed" => return Self::LiveValidation,
            "Directory identity changed; index refresh pending" => return Self::IdentityChanged,
            "Access denied" | "Authorization failed" => return Self::AccessDenied,
            "Path not found in index" | "Invalid path" => return Self::NotFound,
            _ => {}
        }
        let lower = message.to_ascii_lowercase();
        if lower.contains("server busy") {
            Self::Busy
        } else if lower.contains("search service timeout") {
            Self::Timeout
        } else if lower.contains("search service not available") {
            Self::ServiceUnavailable
        } else if TRANSPORT_ERRORS.iter().any(|error| lower.contains(error)) {
            Self::Transport
        } else {
            Self::Other
        }
    }

    /// Privacy-safe label for diagnostics.
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Busy => "busy",
            Self::ScopePreparing => "scope_preparing",
            Self::RefreshPending => "refresh_pending",
            Self::SizesNotLoaded => "sizes_not_loaded",
            Self::SizesUnavailable => "sizes_unavailable",
            Self::VolumeNotReady => "volume_not_ready",
            Self::VolumeNotIndexed => "volume_not_indexed",
            Self::VolumePaused => "volume_paused",
            Self::ServiceUnavailable => "service_unavailable",
            Self::Transport => "transport",
            Self::Timeout => "timeout",
            Self::LiveValidation => "live_validation",
            Self::IdentityChanged => "identity_changed",
            Self::AccessDenied => "access_denied",
            Self::NotFound => "not_found",
            Self::Cancelled => "cancelled",
            Self::Other => "other",
        }
    }

    /// The service could not answer for the volume right now; the folder
    /// itself was not refused. Such folders are asked again as soon as their
    /// volume answers.
    pub(super) fn is_service_state(self) -> bool {
        matches!(
            self,
            Self::Busy
                | Self::ScopePreparing
                | Self::RefreshPending
                | Self::SizesNotLoaded
                | Self::SizesUnavailable
                | Self::VolumeNotReady
                | Self::VolumeNotIndexed
                | Self::VolumePaused
                | Self::ServiceUnavailable
                | Self::Transport
                | Self::Timeout
        )
    }

    /// The service is expected to answer within seconds. Not so when it is
    /// stopped or its size load failed (retried over minutes): the panel
    /// then shows the size as unavailable instead of still calculating.
    pub(super) fn is_temporary(self) -> bool {
        self.is_service_state()
            && !matches!(self, Self::SizesUnavailable | Self::ServiceUnavailable)
    }

    /// Worth asking again within the retry budget. A failed size load is
    /// retried by the service over minutes, and a stopped service does not
    /// come back in two seconds.
    fn is_retryable(self) -> bool {
        matches!(
            self,
            Self::Busy
                | Self::ScopePreparing
                | Self::RefreshPending
                | Self::SizesNotLoaded
                | Self::VolumeNotReady
                | Self::VolumeNotIndexed
                | Self::Transport
                | Self::Timeout
                | Self::LiveValidation
                | Self::IdentityChanged
        )
    }
}

/// Asks the service for the size of `folder_path`, again while the error is
/// worth retrying, for at most `budget` (zero: a single attempt).
/// Panel request IDs start at one; zero denotes a list query.
pub(super) fn query_with_retry(
    client: &FolderSizeClient,
    folder_path: &Path,
    cancel: &Arc<AtomicBool>,
    budget: Duration,
    panel_request_id: u64,
) -> Result<Sizes, String> {
    query_until_cancelled(
        client,
        folder_path,
        || cancel.load(Ordering::Acquire),
        budget,
        panel_request_id,
    )
}

/// Previews must also stop an in-flight IPC read when the final refresh is due.
pub(super) fn query_until_cancelled(
    client: &FolderSizeClient,
    folder_path: &Path,
    cancelled: impl Fn() -> bool,
    budget: Duration,
    panel_request_id: u64,
) -> Result<Sizes, String> {
    with_retries(folder_path, panel_request_id, budget, &cancelled, || {
        client.folder_size(folder_path, &cancelled)
    })
}

/// Both the list and the panel share one retry deadline per IPC request.
pub(super) fn with_retries<T>(
    path: &Path,
    panel_request_id: u64,
    budget: Duration,
    cancelled: impl Fn() -> bool,
    mut query: impl FnMut() -> Result<T, String>,
) -> Result<T, String> {
    let mut diagnostic = super::folder_size_diagnostics::Query::new(path, panel_request_id);
    let deadline = Instant::now() + budget;
    let mut retry_delay = INITIAL_RETRY_DELAY;

    loop {
        if cancelled() {
            diagnostic.outcome("cancelled");
            return Err("cancelled".to_string());
        }

        diagnostic.attempt();
        let error = match query() {
            Ok(sizes) => {
                diagnostic.outcome("completed");
                return Ok(sizes);
            }
            Err(error) => error,
        };
        let kind = ErrorKind::of(&error);
        if kind == ErrorKind::Cancelled {
            diagnostic.outcome("cancelled");
            return Err(error);
        }
        diagnostic.error_kind(kind.label());

        let delay = if kind == ErrorKind::Busy {
            retry_delay.max(BUSY_MIN_RETRY_DELAY)
        } else {
            retry_delay
        };
        if !kind.is_retryable() || Instant::now() + delay >= deadline {
            return Err(error);
        }

        // Sleep in small steps to remain responsive to cancel.
        let sleep_end = Instant::now() + delay;
        while Instant::now() < sleep_end {
            if cancelled() {
                diagnostic.outcome("cancelled");
                return Err("cancelled".to_string());
            }
            let remaining = sleep_end.saturating_duration_since(Instant::now());
            std::thread::sleep(remaining.min(Duration::from_millis(50)));
        }
        retry_delay = (retry_delay * 2).min(MAX_RETRY_DELAY);
    }
}

/// Volumes whose service could not answer. The batch worker fails their
/// other folders at once instead of asking, since each would spend the whole
/// retry budget, and lets one folder ask once per `VOLUME_PAUSE`. Both
/// workers record their outcomes, so a size the panel gets ends the pause
/// before the folders the list parked are asked again.
#[derive(Default)]
pub(super) struct VolumePauses {
    paused_until: HashMap<String, Instant>,
}

/// The pauses shared by the panel and batch workers. Never held across a
/// query.
pub(super) fn volume_pauses() -> MutexGuard<'static, VolumePauses> {
    static PAUSES: OnceLock<Mutex<VolumePauses>> = OnceLock::new();
    PAUSES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

impl VolumePauses {
    /// The retry budget to ask for `path` with, or `None` while its volume
    /// is paused. The first folder after a pause asks once.
    pub(super) fn budget(&self, path: &Path, now: Instant) -> Option<Duration> {
        let paused_until = crate::app::folder_size_state::volume_root(path)
            .and_then(|volume| self.paused_until.get(&volume).copied());
        match paused_until {
            None => Some(RETRY_BUDGET),
            Some(until) if now < until => None,
            Some(_) => Some(Duration::ZERO),
        }
    }

    pub(super) fn record<T>(&mut self, path: &Path, result: &Result<T, String>, now: Instant) {
        let Some(volume) = crate::app::folder_size_state::volume_root(path) else {
            return;
        };
        match result {
            Ok(_) => {
                self.paused_until.remove(&volume);
            }
            Err(error) if ErrorKind::of(error).is_service_state() => {
                self.paused_until.insert(volume, now + VOLUME_PAUSE);
            }
            Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_state_failures_are_told_apart_from_folder_refusals() {
        for error in [
            "Server busy, try again later",
            mtt_search_protocol::ACCESS_SCOPE_PREPARING,
            "Index refresh pending",
            "Sizes unavailable",
            "Sizes not loaded",
            "Pipe closed during read",
            "Search service timeout waiting response (8000ms)",
            "Search service not available: pipe not found",
            VOLUME_PAUSED,
        ] {
            assert!(ErrorKind::of(error).is_service_state(), "{error}");
        }
        for error in [
            "Access denied",
            "Path not found in index",
            "Live path validation failed",
            // Names one folder whose index entry is stale: no volume state.
            "Directory identity changed; index refresh pending",
        ] {
            assert!(!ErrorKind::of(error).is_service_state(), "{error}");
        }
    }

    #[test]
    fn a_stopped_service_or_failed_size_load_is_not_temporary() {
        for error in [
            "Index refresh pending",
            mtt_search_protocol::ACCESS_SCOPE_PREPARING,
            "Pipe closed during read",
        ] {
            assert!(ErrorKind::of(error).is_temporary(), "{error}");
        }
        for error in [
            "Sizes unavailable",
            "Search service not available: pipe not found",
            "Access denied",
        ] {
            assert!(!ErrorKind::of(error).is_temporary(), "{error}");
        }
    }

    #[test]
    fn only_transient_errors_are_retried() {
        for error in [
            "Server busy, try again later",
            mtt_search_protocol::ACCESS_SCOPE_PREPARING,
            "Index refresh pending",
            "Live path validation failed",
            "Directory identity changed; index refresh pending",
        ] {
            assert!(ErrorKind::of(error).is_retryable(), "{error}");
        }
        for error in [
            "Access denied",
            // Retried by the service over minutes.
            "Sizes unavailable",
            "Search service not available: pipe not found",
            VOLUME_PAUSED,
            "cancelled",
        ] {
            assert!(!ErrorKind::of(error).is_retryable(), "{error}");
        }
    }

    #[test]
    fn a_volume_that_cannot_answer_is_paused_then_probed_once() {
        let mut pauses = VolumePauses::default();
        let folder = Path::new(r"C:\Data\Folder");
        let sibling = Path::new(r"c:\Data\Other");
        let elsewhere = Path::new(r"D:\Data\Folder");
        let now = Instant::now();
        assert_eq!(pauses.budget(folder, now), Some(RETRY_BUDGET));

        pauses.record(folder, &Err::<(), _>("Index refresh pending".into()), now);
        assert_eq!(pauses.budget(sibling, now), None);
        assert_eq!(pauses.budget(elsewhere, now), Some(RETRY_BUDGET));
        assert_eq!(
            pauses.budget(sibling, now + VOLUME_PAUSE),
            Some(Duration::ZERO)
        );

        pauses.record(sibling, &Ok((1, 1, 0)), now + VOLUME_PAUSE);
        assert_eq!(
            pauses.budget(folder, now + VOLUME_PAUSE),
            Some(RETRY_BUDGET)
        );
    }

    #[test]
    fn a_refused_folder_does_not_pause_its_volume() {
        let mut pauses = VolumePauses::default();
        let now = Instant::now();
        pauses.record(
            Path::new(r"C:\Data\Protected"),
            &Err::<(), _>("Access denied".into()),
            now,
        );
        pauses.record(
            Path::new(r"C:\Data\Moved"),
            &Err::<(), _>("Directory identity changed; index refresh pending".into()),
            now,
        );
        assert_eq!(
            pauses.budget(Path::new(r"C:\Data\Folder"), now),
            Some(RETRY_BUDGET)
        );
    }
}
