//! Maintenance while the search overlay is closed and the UI may be asleep.

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use mtt_search_protocol::VolumeStatus;

use super::{GlobalSearchRequest, SearchCancellation};
use crate::infrastructure::{
    global_search, indexing_drives, user_session_search::UserSessionSearchIndex,
};

const RESCAN_DRAIN_INTERVAL: Duration = Duration::from_secs(30);
// Normal UI status requests arrive every 30 seconds. Only fill longer gaps,
// within the service's 90-second window for renewing folder permissions.
const SCOPE_CHECK_INTERVAL: Duration = Duration::from_secs(60);
// One missed check can consume the rest of the 90-second renewal window.
// Space busy retries as for the foreground folder-size client.
const BUSY_RETRY_DELAY: Duration = Duration::from_millis(250);

fn needs_checks(volumes: &[VolumeStatus], indexes_nothing: bool) -> bool {
    // The service can answer before drive discovery publishes its first index.
    if volumes.is_empty() {
        return !indexes_nothing;
    }
    volumes
        .iter()
        .any(|volume| matches!(volume.state.as_str(), "ready" | "scanning" | "not_started"))
}

// An incomplete journal can defer the renewal. Once the service reports
// scan progress, the work is underway.
fn access_waiting(volumes: &[VolumeStatus]) -> bool {
    volumes
        .iter()
        .any(|v| v.state == "ready" && v.access_scope_progress == Some((0, 0)))
}

#[derive(Default)]
pub(super) struct StatusChecks {
    // Keep the deadline across unrelated messages such as folder searches.
    next: Option<Instant>,
    next_is_retry: bool,
    pending: Option<std::thread::JoinHandle<Option<()>>>,
    cancellation: Option<SearchCancellation>,
}

impl StatusChecks {
    // The helper may still be using the pipe. Detach its reply and cancel
    // any further attempt without letting a second helper start alongside it.
    fn cancel_previous(&mut self) {
        if let Some(previous) = self.cancellation.take() {
            previous.cancel();
        }
    }

    // A busy GetStatus may be the last UI request before the window sleeps.
    // Only advance an existing check; a failed request cannot enable polling.
    pub(super) fn retry_after_busy(&mut self, now: Instant) {
        let Some(deadline) = self.next else {
            return;
        };
        if self
            .cancellation
            .as_ref()
            .is_some_and(SearchCancellation::is_cancelled)
        {
            return;
        }
        self.cancel_previous();
        self.next = Some(deadline.min(now + BUSY_RETRY_DELAY));
        self.next_is_retry = true;
    }

    pub(super) fn after_status_check(
        &mut self,
        now: Instant,
        available: bool,
        consecutive_failures: u8,
        volumes: &[VolumeStatus],
    ) {
        // A failed ping or status request did not confirm a renewal. Keep
        // the existing deadline while the service is still considered online.
        if available && consecutive_failures > 0 {
            return;
        }
        self.cancel_previous();
        let indexed = needs_checks(volumes, indexing_drives::indexes_nothing());
        // The last UI poll before going idle may itself have been deferred.
        self.next_is_retry = available && access_waiting(volumes);
        let delay = if self.next_is_retry {
            BUSY_RETRY_DELAY
        } else {
            SCOPE_CHECK_INTERVAL
        };
        self.next = (available && indexed).then(|| now + delay);
    }

    fn wait_time(&self, now: Instant) -> Duration {
        self.next.map_or(RESCAN_DRAIN_INTERVAL, |deadline| {
            deadline
                .saturating_duration_since(now)
                .min(RESCAN_DRAIN_INTERVAL)
        })
    }

    fn check_if_due(
        &mut self,
        now: Instant,
        mut query: impl FnMut() -> Result<Vec<VolumeStatus>, String> + Send + 'static,
    ) {
        if self.next.is_none_or(|deadline| deadline > now) {
            return;
        }
        // An earlier check can still be using the pipe when a UI retry falls
        // due. Keep the retry pending until the helper is free.
        if self.pending.as_ref().is_some_and(|job| !job.is_finished()) {
            self.next = Some(now + BUSY_RETRY_DELAY);
            return;
        }
        let cancellation = self.cancellation.get_or_insert_default().clone();
        if cancellation.is_cancelled() {
            self.pending = None;
            self.next = None;
            return;
        }
        self.next = Some(now + SCOPE_CHECK_INTERVAL);
        let is_retry = std::mem::take(&mut self.next_is_retry);
        // A slow pipe must not delay a search arriving during maintenance.
        self.pending = crate::spawn_named("folder-size-status", move || {
            let attempts = if is_retry { 1 } else { 2 };
            for attempt in 0..attempts {
                if attempt > 0 {
                    std::thread::sleep(BUSY_RETRY_DELAY);
                }
                if cancellation.is_cancelled() {
                    return;
                }
                let retry = match query() {
                    Ok(volumes) => {
                        if !needs_checks(&volumes, indexing_drives::indexes_nothing()) {
                            cancellation.cancel();
                            return;
                        }
                        access_waiting(&volumes)
                    }
                    Err(error) => global_search::is_transient_status_error(&error),
                };
                if !retry {
                    return;
                }
            }
        })
        .ok();
    }

    pub(super) fn wait_for_request(
        &mut self,
        receiver: &Receiver<GlobalSearchRequest>,
        session_index: &mut UserSessionSearchIndex,
    ) -> Option<GlobalSearchRequest> {
        loop {
            match receiver.recv_timeout(self.wait_time(Instant::now())) {
                Ok(request) => return Some(request),
                Err(RecvTimeoutError::Disconnected) => return None,
                Err(RecvTimeoutError::Timeout) => {
                    self.check_if_due(Instant::now(), || {
                        // No drive discovery, UI delivery or repaint while idle.
                        global_search::get_status().map(|status| status.volumes)
                    });
                    // A completed rescan can hold a second copy of an entire volume.
                    session_index.drain_completed_rescans();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn volume(state: &str) -> VolumeStatus {
        VolumeStatus {
            drive_letter: 'C',
            state: state.into(),
            files_indexed: 0,
            phase: state.into(),
            phase_progress: None,
            phase_total: None,
            sizes_loading: false,
            access_scope_progress: None,
        }
    }

    #[test]
    fn only_confirmed_status_checks_postpone_idle_maintenance() {
        let mut checks = StatusChecks::default();
        let now = Instant::now();
        let ready = [volume("ready")];
        checks.after_status_check(now, true, 0, &ready);
        let due = now + SCOPE_CHECK_INTERVAL;
        assert_eq!(checks.wait_time(now), RESCAN_DRAIN_INTERVAL);
        let one_second = Duration::from_secs(1);
        checks.after_status_check(due - one_second, true, 1, &ready);
        assert_eq!(checks.wait_time(due - one_second), one_second);
        assert_eq!(checks.wait_time(due), Duration::ZERO);
        checks.after_status_check(due, true, 0, &[volume("scanning")]);
        assert_eq!(checks.next, Some(due + SCOPE_CHECK_INTERVAL));
        checks.after_status_check(due, false, 2, &ready);
        assert!(checks.next.is_none());
        checks.after_status_check(due, true, 0, &[volume("error")]);
        assert!(checks.next.is_none());
        checks.after_status_check(due, true, 0, &[volume("redacted")]);
        assert!(checks.next.is_none());
    }

    #[test]
    fn an_empty_status_during_drive_discovery_keeps_maintenance_scheduled() {
        assert!(needs_checks(&[], false));
        assert!(!needs_checks(&[], true));
    }

    #[test]
    fn an_idle_reply_with_no_eligible_volume_stops_checks_until_the_ui_confirms_one() {
        let mut checks = StatusChecks::default();
        let now = Instant::now();
        let ready = [volume("ready")];
        checks.after_status_check(now, true, 0, &ready);
        let due = now + SCOPE_CHECK_INTERVAL;
        assert_eq!(
            count_attempts(&mut checks, due, Ok(vec![volume("redacted")])),
            1
        );
        checks.retry_after_busy(due);
        let later = due + SCOPE_CHECK_INTERVAL;
        checks.check_if_due(later, || Ok(Vec::new()));
        assert!(checks.pending.is_none());
        assert!(checks.next.is_none());
        checks.after_status_check(later, true, 0, &ready);
        assert_eq!(checks.next, Some(later + SCOPE_CHECK_INTERVAL));
    }

    fn idle_status_attempts(result: Result<Vec<VolumeStatus>, String>) -> usize {
        let mut checks = StatusChecks::default();
        let now = Instant::now();
        checks.after_status_check(now, true, 0, &[volume("ready")]);
        count_attempts(&mut checks, now + SCOPE_CHECK_INTERVAL, result)
    }

    fn count_attempts(
        checks: &mut StatusChecks,
        due: Instant,
        result: Result<Vec<VolumeStatus>, String>,
    ) -> usize {
        let (sent, calls) = mpsc::channel();
        checks.check_if_due(due, move || {
            sent.send(()).unwrap();
            result.clone()
        });
        let job = checks
            .pending
            .take()
            .expect("scheduled check did not start");
        assert_eq!(job.join().unwrap(), Some(()));
        calls.iter().count()
    }

    #[test]
    fn a_transient_idle_failure_gets_one_retry_and_a_permanent_error_gets_none() {
        let attempts = |error: &str| idle_status_attempts(Err(error.into()));
        assert_eq!(attempts("All pipe instances are busy"), 2);
        assert_eq!(attempts("Server busy, try again later"), 2);
        assert_eq!(attempts("Pipe closed during write"), 2);
        assert_eq!(attempts("Authorization failed"), 1);
    }

    #[test]
    fn idle_maintenance_rechecks_deferred_access_once_but_leaves_a_running_scan_alone() {
        let mut drive = volume("ready");
        assert_eq!(idle_status_attempts(Ok(vec![drive.clone()])), 1);
        drive.access_scope_progress = Some((0, 0));
        assert_eq!(idle_status_attempts(Ok(vec![drive.clone()])), 2);
        drive.access_scope_progress = Some((2, 10));
        assert_eq!(idle_status_attempts(Ok(vec![drive])), 1);
    }

    #[test]
    fn going_idle_after_a_deferred_ui_check_keeps_one_early_retry() {
        let mut checks = StatusChecks::default();
        let now = Instant::now();
        let mut drive = volume("ready");
        drive.access_scope_progress = Some((0, 0));
        checks.after_status_check(now, true, 0, std::slice::from_ref(&drive));
        assert_eq!(checks.wait_time(now), BUSY_RETRY_DELAY);
        let due = now + BUSY_RETRY_DELAY;
        assert_eq!(count_attempts(&mut checks, due, Ok(vec![drive])), 1);
        assert_eq!(checks.next, Some(due + SCOPE_CHECK_INTERVAL));
    }

    #[test]
    fn a_busy_ui_check_before_idle_gets_one_retry_without_postponing_earlier_work() {
        let mut checks = StatusChecks::default();
        let now = Instant::now();
        let ready = [volume("ready")];
        checks.after_status_check(now, true, 0, &ready);
        let busy = now + Duration::from_secs(2);
        checks.retry_after_busy(busy);
        checks.after_status_check(busy, true, 1, &ready);
        assert_eq!(checks.wait_time(busy), BUSY_RETRY_DELAY);
        let due = busy + BUSY_RETRY_DELAY;
        assert_eq!(
            count_attempts(&mut checks, due, Err("Server busy".into())),
            1
        );
        let earlier = due + SCOPE_CHECK_INTERVAL;
        checks.retry_after_busy(earlier - BUSY_RETRY_DELAY / 2);
        assert_eq!(checks.next, Some(earlier));
        checks.after_status_check(earlier, false, 3, &ready);
        checks.retry_after_busy(earlier);
        assert!(checks.next.is_none());
    }

    #[test]
    fn a_previous_idle_check_cannot_consume_a_deferred_ui_retry() {
        check_late_reply(false);
    }

    #[test]
    fn a_previous_idle_check_cannot_consume_a_busy_ui_retry() {
        check_late_reply(true);
    }

    fn check_late_reply(busy: bool) {
        let mut checks = StatusChecks::default();
        let now = Instant::now();
        let mut drive = volume("ready");
        checks.after_status_check(now, true, 0, std::slice::from_ref(&drive));
        let (release, wait) = mpsc::channel();
        let (running, entered) = mpsc::channel();
        let started = now + SCOPE_CHECK_INTERVAL;
        checks.check_if_due(started, move || {
            running.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
            Ok(vec![volume("redacted")])
        });
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
        if busy {
            checks.retry_after_busy(started);
            checks.after_status_check(started, true, 1, std::slice::from_ref(&drive));
        } else {
            drive.access_scope_progress = Some((0, 0));
            checks.after_status_check(started, true, 0, std::slice::from_ref(&drive));
        }
        let due = started + BUSY_RETRY_DELAY;
        checks.check_if_due(due, || panic!("concurrent idle check"));
        release.send(()).unwrap();
        assert_eq!(checks.pending.take().unwrap().join().unwrap(), Some(()));
        assert_eq!(checks.wait_time(due), BUSY_RETRY_DELAY);
        let retry = due + BUSY_RETRY_DELAY;
        assert_eq!(count_attempts(&mut checks, retry, Ok(vec![drive])), 1);
        assert_eq!(checks.next, Some(retry + SCOPE_CHECK_INTERVAL));
    }

    #[test]
    fn a_slow_idle_check_leaves_the_worker_free_and_does_not_overlap_another() {
        let mut checks = StatusChecks::default();
        let now = Instant::now();
        checks.after_status_check(now, true, 0, &[volume("ready")]);
        let (release, wait) = mpsc::channel();
        checks.check_if_due(now + RESCAN_DRAIN_INTERVAL, || panic!("too soon"));
        assert!(checks.pending.is_none());
        checks.check_if_due(now + SCOPE_CHECK_INTERVAL, move || {
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
            Ok(Vec::new())
        });
        let first = checks.pending.as_ref().unwrap().thread().id();
        checks.check_if_due(now + 2 * SCOPE_CHECK_INTERVAL, || panic!("duplicate"));
        let job = checks.pending.take().unwrap();
        assert_eq!(job.thread().id(), first);
        release.send(()).unwrap();
        assert_eq!(job.join().unwrap(), Some(()));
    }
}
